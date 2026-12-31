//! Loads and saves the history around each model call.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::transcript::{Entry, MessageList, Origin};
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{
    BoxFuture, ChatContext, Middleware, MiddlewareFuture, Next, Session, StreamWatch, keys,
};

use super::digest::results_of;
use super::gate::SaveGate;
use super::{LOCAL_HISTORY_CONVERSATION, settlement};

const REAL_ID: &str = "require_per_service_call_history_persistence cannot be used when the chat client returns a real conversation_id.";
const REAL_CONVERSATION: &str = "require_per_service_call_history_persistence cannot be used with an existing service-managed conversation.";
const NO_ID: &str = "require_per_service_call_history_persistence is enabled with a chat client that stores history server-side, but the client returned no conversation_id; cross-turn history may not resume. Set store=False to load and resume from the history instead.";

/// Messages with the id of the history or of the provider that gave them.
pub type NamedMessages = (Arc<str>, Vec<Message>);

/// The histories of an agent, for a run that saves after each model call.
pub trait CallHistory: Send + Sync {
    /// The ids of the histories that the model is meant to read. When the service keeps the conversation, nothing reads them, and a
    /// warning says so.
    fn read_ids(&self) -> Vec<Arc<str>>;

    /// The messages of all histories that the model reads, each list with the id of its history. It runs before each model call but the
    /// first one: that one uses the messages that the agent prepared.
    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<NamedMessages>>>;

    /// Saves one model call. The tools of the answer start after it.
    fn save<'a>(&'a self, session: &'a Session, call: &'a SavedCall) -> BoxFuture<'a, Result<()>>;
}

/// One model call for a history.
#[derive(Debug, Clone, Default)]
pub struct SavedCall {
    /// The messages of context providers, each list with the id of its provider.
    pub context: Vec<NamedMessages>,
    /// The new messages of the request, as the innermost middleware left them: from the caller, or the results of tools.
    pub input: Vec<Message>,
    /// The complete answer, without the `response_id`: a later run must not continue from the middle of this one.
    pub response: ChatResponse,
}

/// Chat middleware that loads and saves the history around each model call of one run.
///
/// Its place is inside of the middleware of the agent and of the caller, and outside of the middleware of the context providers. So the
/// history has what was really sent.
///
/// The save of a call is complete before the tools of its answer start. Results of the last tools are saved with the next call; until
/// then they are in the record of the session.
pub struct SaveEachCall {
    shared: Arc<Shared>,
    service_keeps: bool,
}

struct Shared {
    history: Arc<dyn CallHistory>,
    session: Session,
    gate: Option<SaveGate>,
    progress: Mutex<Progress>,
}

/// What this run has saved.
#[derive(Default)]
struct Progress {
    /// All results in the saved messages.
    results: Vec<String>,
    /// Messages that wait behind the gate. The next model call needs them, and no history has them yet.
    waiting: Vec<Waiting>,
}

struct Waiting {
    is_saved: Arc<AtomicBool>,
    messages: Vec<Message>,
}

impl SaveEachCall {
    /// For one run. `service_keeps`: the model service keeps the conversation too. Then the model gets no history from here, and each
    /// call is only saved.
    pub fn new(history: Arc<dyn CallHistory>, session: Session, service_keeps: bool) -> Self {
        let shared = Shared {
            history,
            session,
            gate: None,
            progress: Mutex::default(),
        };
        Self {
            shared: Arc::new(shared),
            service_keeps,
        }
    }

    /// Saves through a gate. Do it before the run starts.
    #[must_use]
    pub fn with_gate(mut self, gate: SaveGate) -> Self {
        if let Some(shared) = Arc::get_mut(&mut self.shared) {
            shared.gate = Some(gate);
        }
        self
    }

    /// Before the run: a history of the program cannot go on with a conversation of the service.
    ///
    /// # Errors
    ///
    /// The run has a conversation id or another mark of a conversation, and the service does not keep this run.
    pub fn check(service_keeps: bool, has_conversation: bool) -> Result<()> {
        if has_conversation && !service_keeps {
            return Err(Error::new(
                ErrorKind::AgentInvalidRequest,
                REAL_CONVERSATION,
            ));
        }
        Ok(())
    }

    fn warn_of_unread(&self) {
        for id in self.shared.history.read_ids() {
            tracing::warn!(
                "HistoryProvider '{id}' has load_messages=True but the chat client stores history server-side; skipping local history load and relying on the service-managed conversation. Set store=False to load from the provider, or load_messages=False to silence this warning."
            );
        }
    }

    /// Makes the messages of a later call: the history, the context, and what is new.
    async fn load(&self, context: &mut ChatContext) -> Result<()> {
        let mut entries: Vec<Entry> = Vec::new();
        for (id, messages) in self.shared.history.load(&self.shared.session).await? {
            let messages = messages.into_iter();
            entries.extend(messages.map(|one| Entry::new(one, Origin::History(Arc::clone(&id)))));
        }
        let id: Arc<str> = keys::HISTORY.into();
        let waiting = self.shared.waiting_messages().into_iter();
        entries.extend(waiting.map(|one| Entry::new(one, Origin::History(Arc::clone(&id)))));
        let list = &mut context.request.messages;
        let mut new = Vec::new();
        for entry in std::mem::take(list.entries_mut()) {
            match entry.origin {
                Origin::History(_) if !is_left(&entry) => {}
                Origin::Context(_) => entries.push(entry),
                _ => new.push(entry),
            }
        }
        entries.extend(new);
        *list.entries_mut() = entries;
        Ok(())
    }
}

impl Middleware<ChatContext> for SaveEachCall {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            if self.service_keeps {
                if context.request.call.index <= 1 {
                    self.warn_of_unread();
                }
            } else {
                if context.request.call.index > 1 {
                    self.load(context).await?;
                }
                let options = &mut context.request.options;
                let id = options.conversation_id.take();
                options.conversation_id = id.filter(|id| id != LOCAL_HISTORY_CONVERSATION);
            }
            next.run(context).await?;
            let saver = Saver {
                shared: Arc::clone(&self.shared),
                service_keeps: self.service_keeps,
                call: Some(sent(&context.request.messages)),
            };
            context.change_reply(|reply| reply.watch(saver));
            Ok(())
        })
    }
}

/// True for a message of a run that failed. No history has it.
fn is_left(entry: &Entry) -> bool {
    matches!(&entry.origin, Origin::History(id) if **id == *keys::SETTLEMENT)
}

/// The messages of the request that a history does not have. A summary is only for the model.
fn sent(messages: &MessageList) -> SavedCall {
    let mut call = SavedCall::default();
    for entry in messages.entries() {
        let message = || (*entry.message).clone();
        match &entry.origin {
            Origin::Context(id) => match call.context.iter_mut().find(|(known, _)| known == id) {
                Some((_, messages)) => messages.push(message()),
                None => call.context.push((Arc::clone(id), vec![message()])),
            },
            Origin::History(_) if !is_left(entry) => {}
            _ if is_summary(entry) => {}
            _ => call.input.push(message()),
        }
    }
    call
}

fn is_summary(entry: &Entry) -> bool {
    let group = entry.marks.group.as_ref();
    group.is_some_and(|group| {
        !group.summary_of_messages.is_empty() || !group.summary_of_groups.is_empty()
    })
}

/// Saves a call when its answer is complete.
struct Saver {
    shared: Arc<Shared>,
    service_keeps: bool,
    call: Option<SavedCall>,
}

impl StreamWatch<ChatResponseUpdate, ChatResponse> for Saver {
    fn end(&mut self, end: Result<ChatResponse>) -> BoxFuture<'_, Result<ChatResponse>> {
        Box::pin(async move {
            let response = end?;
            match self.call.take() {
                Some(call) => self.save(call, response).await,
                None => Ok(response),
            }
        })
    }
}

impl Saver {
    async fn save(&self, mut call: SavedCall, mut response: ChatResponse) -> Result<ChatResponse> {
        if self.service_keeps {
            if response.conversation_id.is_none() {
                // Each time: it is easy to miss, and a later run silently knows nothing of this one.
                tracing::warn!("{NO_ID}");
            }
        } else if response.conversation_id.is_some() {
            return Err(Error::new(ErrorKind::ChatClientInvalidResponse, REAL_ID));
        }
        call.response = response.clone();
        call.response.response_id = None;
        if let Err(error) = Shared::save(&self.shared, call).await {
            return Err(if self.service_keeps {
                error.with_detail(AcceptedAnswer(response))
            } else {
                error
            });
        }
        if !self.service_keeps {
            // The history has the request and the answer, so the loop sends only what comes after them.
            response.conversation_id = Some(LOCAL_HISTORY_CONVERSATION.to_owned());
            response.response_id = None;
        }
        Ok(response)
    }
}

impl Shared {
    async fn save(shared: &Arc<Self>, call: SavedCall) -> Result<()> {
        let Some(gate) = &shared.gate else {
            return shared.save_now(&call).await;
        };
        let is_saved = Arc::new(AtomicBool::new(false));
        let messages = call.input.iter().chain(&call.response.messages);
        let waiting = Waiting {
            is_saved: Arc::clone(&is_saved),
            messages: messages.cloned().collect(),
        };
        let shared = Arc::clone(shared);
        shared.progress().waiting.push(waiting);
        gate.save(async move {
            shared.save_now(&call).await?;
            is_saved.store(true, Ordering::Release);
            Ok(())
        })
        .await
    }

    /// Saves in all histories, and then marks the results as saved. A result that one history does not have stays in the record.
    async fn save_now(&self, call: &SavedCall) -> Result<()> {
        self.history.save(&self.session, call).await?;
        let mut progress = self.progress();
        let messages = call.input.iter().chain(&call.response.messages);
        progress.results.extend(results_of(messages));
        let is_covered = {
            let results = || progress.results.iter().cloned();
            settlement::is_covered(&self.session, results)?
        };
        if is_covered {
            settlement::commit(&self.session)?;
            progress.results.clear();
        }
        Ok(())
    }

    /// The messages behind the gate that no history has yet.
    fn waiting_messages(&self) -> Vec<Message> {
        let mut progress = self.progress();
        progress
            .waiting
            .retain(|one| !one.is_saved.load(Ordering::Acquire));
        let waiting = progress.waiting.iter();
        waiting.flat_map(|one| one.messages.clone()).collect()
    }

    fn progress(&self) -> MutexGuard<'_, Progress> {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The service took the request and gave a complete answer, and then a save failed. So the conversation of the service goes on from
/// this answer, and the results of the request are not open any more.
pub(super) struct AcceptedAnswer(pub(super) ChatResponse);

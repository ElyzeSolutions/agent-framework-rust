//! Loads and saves the history around each model call.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::transcript::{Entry, MessageList, Origin, Transcript};
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Error, ErrorKind, Letters, Message, Raw, Result, Role,
    spaced_json,
};
use agent_framework_core::{
    BoxFuture, ChatContext, Middleware, MiddlewareFuture, Next, Session, StreamWatch, keys,
};

use super::answer::HeldAnswer;
use super::digest::{Counted, results_of};
use super::gate::SaveGate;
use super::{LOCAL_HISTORY_CONVERSATION, settlement, taken};
use crate::layout::arrange;

const REAL_ID: &str = "require_per_service_call_history_persistence cannot be used when the chat client returns a real conversation_id.";
const REAL_CONVERSATION: &str = "require_per_service_call_history_persistence cannot be used with an existing service-managed conversation.";
const NO_HISTORY: &str = "require_per_service_call_history_persistence is enabled, but the agent has no history. Chat history will not be persisted.";
const NO_ID: &str = "require_per_service_call_history_persistence is enabled with a chat client that stores history server-side, but the client returned no conversation_id; cross-turn history may not resume. Set store=False to load and resume from the history instead.";

/// Messages with the id of the history or of the provider that gave them.
pub type NamedMessages = (Arc<str>, Vec<Message>);

/// The histories of an agent, for a run that saves after each model call.
pub trait CallHistory: Send + Sync {
    /// True when there is no history at all. Then nothing is loaded or saved, and a warning in each run says so.
    fn is_empty(&self) -> bool {
        false
    }

    /// The ids of the histories that the model is meant to read. When the service keeps the conversation, nothing reads them, and a
    /// warning says so.
    fn read_ids(&self) -> Vec<Arc<str>>;

    /// The messages of all histories that the model reads, each list with the id of its history. It runs before each model call but the
    /// first one: that one uses the messages that the agent prepared.
    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<NamedMessages>>>;

    /// Saves one model call. The tools of the answer start after it.
    ///
    /// When a check decides about this model call alone, the call comes in two parts: first the context and the input with an empty
    /// answer, and then only the answer.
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
    /// What context providers gave this run. Each model call needs it, and a history usually does not save it.
    context: Vec<Entry>,
    /// The marks of the messages of the first model call, without results. They say where the run starts in a loaded history.
    start: Vec<String>,
    /// How often this run gave each message to the histories.
    saved: HashMap<String, usize>,
}

struct Waiting {
    /// The save ran, or the check refused the answer. In both cases it must not go to the model from here.
    is_over: Arc<AtomicBool>,
    input: Vec<Message>,
    answer: HeldAnswer,
}

/// Belongs to a save that waits.
struct Over(Arc<AtomicBool>);

impl Drop for Over {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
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

    /// Saves through a gate. Do it before the run starts. A [`SaveGate`] in the metadata of a model call goes before it, for this
    /// call.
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
        self.shared.add_context(&mut entries);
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
        // The history has all that the earlier requests of this run left out, for example calls that wait for a person.
        let mut conversation = Transcript::new();
        *conversation.entries_mut() = entries;
        arrange(&mut conversation);
        std::mem::swap(list.entries_mut(), conversation.entries_mut());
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
            if self.shared.history.is_empty() {
                if context.request.call.index <= 1 {
                    tracing::warn!("{NO_HISTORY}");
                }
                return next.run(context).await;
            }
            if let (2.., Some(gate)) = (context.request.call.index, &self.shared.gate) {
                gate.release_ends().await?;
            }
            if self.service_keeps {
                if context.request.call.index <= 1 {
                    self.warn_of_unread();
                }
            } else {
                if context.request.call.index > 1 {
                    self.load(context).await?;
                } else {
                    self.shared.keep_context(&context.request.messages);
                }
                let options = &mut context.request.options;
                let id = options.conversation_id.take();
                options.conversation_id = id.filter(|id| id != LOCAL_HISTORY_CONVERSATION);
            }
            let own = context.metadata.get::<SaveGate>();
            let has_own_gate = own.is_some();
            let gate = own.or(self.shared.gate.as_ref()).cloned();
            next.run(context).await?;
            let saver = Saver {
                shared: Arc::clone(&self.shared),
                gate,
                has_own_gate,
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

/// A history can give a message back in another form. Its role and its contents stay.
fn mark(message: &Message) -> String {
    let parts = serde_json::json!([message.role, message.contents]);
    spaced_json(&parts, Letters::Unicode, true)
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
    gate: Option<SaveGate>,
    /// The gate belongs to this model call.
    has_own_gate: bool,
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
        let accepted = self.service_keeps.then(|| response.clone());
        let (shared, gate) = (&self.shared, self.gate.as_ref());
        shared.keep_start(&call);
        // A stopped run asks for the question, so with two parts the first one counts.
        let held = if self.has_own_gate {
            // The answer can wait longer than the question: a check of the whole run decides about its last text.
            let question = SavedCall {
                context: std::mem::take(&mut call.context),
                input: std::mem::take(&mut call.input),
                response: ChatResponse::default(),
            };
            let held = Shared::save(shared, gate, question, accepted.clone(), true).await?;
            Shared::save(shared, gate, call, accepted, false).await?;
            held
        } else {
            Shared::save(shared, gate, call, accepted, false).await?
        };
        if let Some(held) = held {
            response.raw.append(Raw::new(held));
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
    /// Before the first model call.
    fn keep_context(&self, messages: &MessageList) {
        let entries = messages.entries().iter();
        let context = entries.filter_map(|entry| match &entry.origin {
            // The next calls must not save it again.
            Origin::Context(id) => {
                let mut entry = entry.clone();
                entry.origin = Origin::History(Arc::clone(id));
                Some(entry)
            }
            _ => None,
        });
        self.progress().context = context.collect();
    }

    /// Puts the context of the run where the first model call had it: behind the older messages, and before the ones of this run. So
    /// it never stands between a call and its result.
    ///
    /// A history can have saved the context too. Then it stands directly before the run. An equal message at another place is another
    /// message.
    fn add_context(&self, history: &mut Vec<Entry>) {
        let progress = self.progress();
        if progress.context.is_empty() {
            return;
        }
        let known: Vec<String> = history.iter().map(|entry| mark(&entry.message)).collect();
        let place_of = |start: &String| {
            // The person or a late message can say the same words again.
            let copies = progress.saved.get(start).copied().unwrap_or(1);
            let places = (0..known.len()).rev();
            let places = places.filter(|place| known.get(*place) == Some(start));
            places.take(copies).last()
        };
        let place = progress.start.iter().find_map(place_of);
        let context = progress.context.iter();
        let mut saved: Counted = context.clone().map(|entry| mark(&entry.message)).collect();
        let before = known.iter().take(place.unwrap_or(known.len())).rev();
        let mut there: Counted = before
            .take_while(|mark| saved.take(mark))
            .cloned()
            .collect();
        let new: Vec<Entry> = context
            .filter(|entry| !there.take(&mark(&entry.message)))
            .cloned()
            .collect();
        let place = place.unwrap_or(0);
        history.splice(place..place, new);
    }

    /// Saves now, or when the gate opens. `accepted` is the answer that the service keeps: it goes with the error of a save. It gives a
    /// value when the save still waits.
    ///
    /// `is_question`: the call has no answer here, so a check of the answer does not decide about it.
    async fn save(
        shared: &Arc<Self>,
        gate: Option<&SaveGate>,
        mut call: SavedCall,
        accepted: Option<ChatResponse>,
        is_question: bool,
    ) -> Result<Option<HeldBack>> {
        let with_answer = |error: Error| match accepted {
            Some(answer) => error.with_detail(AcceptedAnswer(answer)),
            None => error,
        };
        let Some(gate) = gate else {
            let saved = shared.save_now(&call).await;
            return saved.map(|()| None).map_err(with_answer);
        };
        let over = Over(Arc::default());
        let answer = HeldAnswer::call(call.response.messages.clone());
        let waiting = Waiting {
            is_over: Arc::clone(&over.0),
            input: call.input.clone(),
            answer: answer.clone(),
        };
        let shared = Arc::clone(shared);
        shared.progress().waiting.push(waiting);
        let allowed = answer.clone();
        let is_saved = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&is_saved);
        let save = async move {
            let _over = over;
            if let Some(messages) = allowed.changed() {
                call.response.messages = messages;
            }
            shared.save_now(&call).await.map_err(with_answer)?;
            done.store(true, Ordering::Release);
            Ok(())
        };
        if is_question {
            gate.save(save).await?;
        } else {
            gate.save_answer(answer, save).await?;
        }
        let held = HeldBack(is_saved);
        Ok((!held.is_saved()).then_some(held))
    }

    /// Saves in all histories, and then marks the results as saved. A result that one history does not have stays in the record.
    async fn save_now(&self, call: &SavedCall) -> Result<()> {
        self.history.save(&self.session, call).await?;
        taken::forget_saved(&self.session, &call.input)?;
        let mut progress = self.progress();
        let messages = call.input.iter().chain(&call.response.messages);
        progress.results.extend(results_of(messages));
        let is_covered = {
            let results = || progress.results.iter().cloned();
            settlement::is_covered(&self.session, results)?
        };
        // The first call of a run has all that earlier runs left, and each later call has the messages that came before it.
        if is_covered || settlement::has_only_texts(&self.session)? {
            settlement::commit(&self.session)?;
            progress.results.clear();
        }
        Ok(())
    }

    fn keep_start(&self, call: &SavedCall) {
        let mut progress = self.progress();
        if progress.context.is_empty() {
            return;
        }
        let messages = call.input.iter().chain(&call.response.messages);
        let messages = messages.filter(|message| message.role != Role::TOOL);
        let marks: Vec<String> = messages.map(mark).collect();
        for mark in &marks {
            *progress.saved.entry(mark.clone()).or_default() += 1;
        }
        if progress.start.is_empty() {
            progress.start = marks;
        }
    }

    /// The messages behind the gate that no history has yet.
    fn waiting_messages(&self) -> Vec<Message> {
        let mut progress = self.progress();
        progress
            .waiting
            .retain(|one| !one.is_over.load(Ordering::Acquire));
        let mut messages = Vec::new();
        for one in &progress.waiting {
            messages.extend_from_slice(&one.input);
            messages.extend(one.answer.messages());
        }
        messages
    }

    fn progress(&self) -> MutexGuard<'_, Progress> {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// On an answer whose save waited behind a gate. While it waits, no history has the question. The check of one model call opens its
/// gate before the loop sees the answer, and the check of a run opens it after the run.
pub(super) struct HeldBack(Arc<AtomicBool>);

impl HeldBack {
    pub(super) fn is_saved(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// The service took the request and gave a complete answer, and then a save failed. So the conversation of the service goes on from
/// this answer, and the results of the request are not open any more.
pub(super) struct AcceptedAnswer(pub(super) ChatResponse);

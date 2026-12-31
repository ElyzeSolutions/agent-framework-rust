//! Gives memories to a run and learns from its answer.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, Message, Result, Role};
use agent_framework_core::{BoxFuture, ContextProvider, FinishedTurn, Session, Turn, Values};
use futures_util::future::join_all;

use crate::{LogText, Mem0Client, Memory, MemoryScope, MemoryScopes};

/// The text before the memories, when the program sets no other one.
pub const DEFAULT_CONTEXT_PROMPT: &str =
    "## Memories\nConsider the following memories when answering user questions:";
/// The id of the provider, when the program sets no other one.
pub const DEFAULT_ID: &str = "mem0";

/// Gives a run the memories of Mem0 that fit its input, and stores the input and the answer after the run.
///
/// Say with [`store_for`](Self::store_for) which ids new memories get, and with [`search_for`](Self::search_for) which memories a run
/// may see. The second never follows from the first.
///
/// A search that fails does not stop the run: the log has the error, and the model gets no memories.
#[derive(Clone)]
pub struct Mem0Provider {
    client: Mem0Client,
    id: Arc<str>,
    scopes: MemoryScopes,
    scopes_of: Option<ScopesOf>,
    context_prompt: Arc<str>,
    log_text: LogText,
    search_input: Option<Choose<Turn>>,
    stored: Option<Choose<FinishedTurn>>,
    skips_failed_storage: bool,
    warned: Arc<AtomicBool>,
}

type Choose<T> = Arc<dyn Fn(&T) -> Vec<Message> + Send + Sync>;

type ScopesOf = Arc<dyn Fn(&Session) -> MemoryScopes + Send + Sync>;

impl Mem0Provider {
    /// A provider that has no ids yet.
    #[must_use]
    pub fn new(client: Mem0Client) -> Self {
        Self {
            client,
            id: DEFAULT_ID.into(),
            scopes: MemoryScopes::default(),
            scopes_of: None,
            context_prompt: DEFAULT_CONTEXT_PROMPT.into(),
            log_text: LogText::default(),
            search_input: None,
            stored: None,
            skips_failed_storage: false,
            warned: Arc::default(),
        }
    }

    /// New memories of all sessions get these ids. Nobody finds them again before you call [`search_for`](Self::search_for).
    #[must_use]
    pub fn store_for(mut self, scope: MemoryScope) -> Self {
        self.scopes.storage = scope;
        self
    }

    /// All sessions look for memories with these ids. The id of an agent finds the memories of **all** people who use it, so set it
    /// only for knowledge that all of them may see.
    #[must_use]
    pub fn search_for(mut self, scope: MemoryScope) -> Self {
        self.scopes.search = Some(scope);
        self
    }

    /// Asks this function once for each session. The answer goes into the state of the session, under the id of the provider. It
    /// takes the place of [`store_for`](Self::store_for) and [`search_for`](Self::search_for).
    #[must_use]
    pub fn scopes_of(
        mut self,
        choose: impl Fn(&Session) -> MemoryScopes + Send + Sync + 'static,
    ) -> Self {
        self.scopes_of = Some(Arc::new(choose));
        self
    }

    /// Sets the id. Two providers of one agent need two ids.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = id.into();
        self
    }

    /// Sets the text before the memories.
    #[must_use]
    pub fn with_context_prompt(mut self, prompt: impl Into<Arc<str>>) -> Self {
        self.context_prompt = prompt.into();
        self
    }

    /// Sets what the log shows of the data of people.
    #[must_use]
    pub fn with_log_text(mut self, text: LogText) -> Self {
        self.log_text = text;
        self
    }

    /// Chooses the messages whose text is the search. Without it, they are the new messages of the caller.
    #[must_use]
    pub fn with_search_input(
        mut self,
        choose: impl Fn(&Turn) -> Vec<Message> + Send + Sync + 'static,
    ) -> Self {
        self.search_input = Some(Arc::new(choose));
        self
    }

    /// Chooses the messages that Mem0 learns from. Without it, they are the new messages of the caller and the answer. In both cases
    /// only texts of a person, of the model and of the system go to Mem0.
    #[must_use]
    pub fn with_stored_messages(
        mut self,
        choose: impl Fn(&FinishedTurn) -> Vec<Message> + Send + Sync + 'static,
    ) -> Self {
        self.stored = Some(Arc::new(choose));
        self
    }

    /// When Mem0 does not store the messages, only the log has the error. Without this, the caller gets the error although the model
    /// answered.
    #[must_use]
    pub fn skip_failed_storage(mut self) -> Self {
        self.skips_failed_storage = true;
        self
    }

    /// The text before the memories.
    #[must_use]
    pub fn context_prompt(&self) -> &str {
        &self.context_prompt
    }

    /// The scopes of a session.
    ///
    /// # Errors
    ///
    /// The ids do not fit, or the state of the session has another form.
    pub fn scopes(&self, session: &Session) -> Result<MemoryScopes> {
        let service = self.client.service();
        let Some(choose) = &self.scopes_of else {
            self.scopes.check(service)?;
            return Ok(self.scopes.clone());
        };
        // A restored session can have a state that somebody else wrote, so it gets the same check.
        if let Some(scopes) = session.get::<MemoryScopes>(&self.id)? {
            scopes.check(service)?;
            return Ok(scopes);
        }
        let scopes = choose(session);
        scopes.check(service)?;
        session.set(&self.id, scopes.clone());
        Ok(scopes)
    }

    /// Deletes the memories that sessions with the storage scope of this one stored.
    ///
    /// # Errors
    ///
    /// The ids do not fit, or the service refused to delete them.
    pub async fn clear(&self, session: &Session) -> Result<()> {
        let scopes = self.scopes(session)?;
        self.client.clear(&scopes.storage, &Values::new()).await
    }

    /// Runs all searches at the same time and joins what they found.
    async fn search(&self, query: &str, scope: &MemoryScope, values: &Values) -> Vec<Memory> {
        let filters = scope.searches();
        let searches = filters
            .iter()
            .map(|filters| self.client.search(query, filters, values));
        let mut known = HashSet::new();
        let mut found = Vec::new();
        for result in join_all(searches).await {
            match result {
                Ok(memories) => found.extend(
                    memories
                        .into_iter()
                        .filter(|memory| memory.id().is_none_or(|id| known.insert(id))),
                ),
                Err(error) => self.log_error("Mem0 did not search for memories", &error, scope),
            }
        }
        found
    }

    fn log_error(&self, message: &'static str, error: &Error, scope: &MemoryScope) {
        tracing::error!(
            error = %Causes(error),
            application_id = scope.application_id,
            agent_id = scope.agent_id,
            thread_id = scope.thread_id,
            user_id = scope.user_id.as_deref().map(|id| self.log_text.of(id)),
            "{message}"
        );
    }

    fn log_found(&self, query: &str, text: &str, count: usize, scope: &MemoryScope) {
        tracing::info!(
            count,
            application_id = scope.application_id,
            agent_id = scope.agent_id,
            thread_id = scope.thread_id,
            user_id = scope.user_id.as_deref().map(|id| self.log_text.of(id)),
            "Mem0 found memories"
        );
        if tracing::enabled!(tracing::Level::TRACE) && !text.is_empty() {
            tracing::trace!(
                input = self.log_text.of(query),
                output = self.log_text.of(text),
                user_id = scope.user_id.as_deref().map(|id| self.log_text.of(id)),
                "the search in Mem0"
            );
        }
    }
}

impl ContextProvider for Mem0Provider {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            mark_feature_used(features::MEM0);
            let scopes = self.scopes(&turn.session)?;
            let Some(scope) = scopes.search else {
                if !self.warned.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        "the Mem0 provider has no scope for searches, so it finds no memories: call `search_for`"
                    );
                }
                return Ok(());
            };
            let query = match &self.search_input {
                Some(choose) => joined_texts(&choose(turn)),
                None => joined_texts(&turn.input),
            };
            if query.is_empty() {
                return Ok(());
            }
            let memories = self.search(&query, &scope, &turn.values).await;
            let texts = memories.iter().filter_map(Memory::text);
            let texts: Vec<_> = texts.filter(|text| !text.trim().is_empty()).collect();
            let mut text = String::new();
            if !texts.is_empty() {
                text = format!("{}\n{}", self.context_prompt, texts.join("\n"));
            }
            self.log_found(&query, &text, memories.len(), &scope);
            if !text.is_empty() {
                turn.add_messages(&self.id, [Message::user(text)]);
            }
            Ok(())
        })
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            mark_feature_used(features::MEM0);
            let scope = self.scopes(&turn.session)?.storage;
            let mut messages = match &self.stored {
                Some(choose) => choose(turn),
                None => [turn.input.as_slice(), &turn.answer.messages].concat(),
            };
            messages.retain(|message| {
                [Role::USER, Role::ASSISTANT, Role::SYSTEM].contains(&message.role)
                    && !message.text().trim().is_empty()
            });
            if messages.is_empty() {
                return Ok(());
            }
            match self.client.add(&messages, &scope, &turn.values).await {
                Err(error) if self.skips_failed_storage => {
                    self.log_error("Mem0 did not store the messages", &error, &scope);
                    Ok(())
                }
                result => result,
            }
        })
    }
}

/// The texts of all messages that have one, each on its own line.
fn joined_texts(messages: &[Message]) -> String {
    let texts = messages.iter().map(Message::text);
    let texts: Vec<_> = texts.filter(|text| !text.trim().is_empty()).collect();
    texts.join("\n")
}

/// An error with its causes. They have no data of a person, see [`Mem0Client`].
struct Causes<'a>(&'a Error);

impl fmt::Display for Causes<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)?;
        let mut next = std::error::Error::source(self.0);
        while let Some(cause) = next {
            write!(f, " {cause}")?;
            next = cause.source();
        }
        Ok(())
    }
}

impl fmt::Debug for Mem0Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mem0Provider")
            .field("id", &self.id)
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

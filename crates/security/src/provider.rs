//! The provider that puts the security into an agent.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{
    BoxFuture, ContextProvider, FinishedTurn, HostNote, Middleware as _, MiddlewareSet, Session,
    Tool, Turn,
};

use crate::host_gate::HostGate;
use crate::memory::hashes;
use crate::replay::Reader;
use crate::run_watch::{RunWatch, Sources, own};
use crate::{Label, LabelTracker, PolicyEnforcer, SECURITY_INSTRUCTIONS, Scope};

const ID: &str = "secure_agent";

/// Adds the whole security to an agent: the [`LabelTracker`], the [`PolicyEnforcer`], the tools for hidden contents, and what the
/// model must know about them.
///
/// It also gives a label to the messages that a run starts with, before any tool can work:
///
/// - What the session had in its label before changes nothing. A restart does not change that.
/// - Everything else from a client, a history or a store counts as a text of a stranger. A label on it can only make it stricter.
/// - A message of another provider counts as one of the program, with the label that it has. Set
///   [`message_labeler`](Self::message_labeler) to decide it yourself.
/// - A summary that this agent writes into its history has the strictest label of the messages that it takes the place of, and not more.
///
/// The policy also decides about the tools that the caller runs, before the caller gets the call. It does not see a call with an unknown
/// name, and it sees nothing when the loop is off: then the caller has to check each call itself.
///
/// A tool that runs another tool itself, with [`Tool::invoke`] or [`Tool::invoke_raw`], is outside of the policy: nobody checks the inner
/// call, and only the result of the outer tool gets a label. So give the outer tool the strictest policy of all tools that it can run, or
/// let the model call these tools. A program that calls tools without an agent puts [`middleware`](Self::middleware) around each call.
///
/// Its place in the list of the providers does not matter for this. The state is in the session, under the id of the provider.
#[derive(Clone)]
pub struct SecureAgent {
    id: Arc<str>,
    tracker: LabelTracker,
    policy: Option<PolicyEnforcer>,
    labeler: Option<Labeler>,
}

/// Says the label of a message from the provider with this id.
pub(crate) type Labeler = Arc<dyn Fn(&str, &Message) -> Label + Send + Sync>;

impl fmt::Debug for SecureAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecureAgent")
            .field("id", &self.id)
            .field("tracker", &self.tracker)
            .field("policy", &self.policy)
            .field("has_labeler", &self.labeler.is_some())
            .finish()
    }
}

impl Default for SecureAgent {
    fn default() -> Self {
        Self::new(LabelTracker::new(), PolicyEnforcer::new())
    }
}

impl SecureAgent {
    /// Puts a tracker and a policy together. Both get the id of the provider as their key in the session.
    #[must_use]
    pub fn new(tracker: LabelTracker, policy: PolicyEnforcer) -> Self {
        let secure = Self {
            id: ID.into(),
            tracker,
            policy: Some(policy.allow_own_tools()),
            labeler: None,
        };
        secure.with_id(ID)
    }

    /// Sets the id. Two of these providers in one agent need two ids.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = id.into();
        self.tracker = self.tracker.session_key(Arc::clone(&self.id));
        let policy = self.policy.take();
        self.policy = policy.map(|policy| policy.session_key(Arc::clone(&self.id)));
        self
    }

    /// Follows the labels, and refuses nothing.
    #[must_use]
    pub fn without_policy(mut self) -> Self {
        self.policy = None;
        self
    }

    /// Asks the program for the label of each message of another provider and of a history. It gets the id of the provider and the
    /// message. The answer counts, and what the message says about itself does not.
    ///
    /// It is also asked about each message that comes while a run works. The id is `late_messages` then.
    ///
    /// For a summary, it gets the messages that the summary took the place of. A run fails when nobody knows these.
    #[must_use]
    pub fn message_labeler(
        mut self,
        label: impl Fn(&str, &Message) -> Label + Send + Sync + 'static,
    ) -> Self {
        self.labeler = Some(Arc::new(label));
        self
    }

    /// The security state of a session.
    #[must_use]
    pub fn scope(&self, session: &Session) -> Scope {
        self.tracker.scope(Some(session))
    }

    /// The tools `quarantined_llm` and `inspect_variable`. The agent gets them with the provider.
    #[must_use]
    pub fn tools(&self) -> Vec<Tool> {
        self.tracker.security_tools()
    }

    /// The tracker and the policy, for calls outside of an agent. An agent gets them with the provider.
    #[must_use]
    pub fn middleware(&self) -> MiddlewareSet {
        let gate = HostGate::new(self.tracker.clone(), self.policy.clone());
        let set = MiddlewareSet::default().with_tool(self.tracker.clone());
        let set = set.with_gate(gate);
        match &self.policy {
            Some(policy) => set.with_tool(policy.clone()),
            None => set,
        }
    }

    /// Joins messages of a client into the label of the conversation. The answer is the new label. A host does this with messages that
    /// no run gets, for example a view of an old conversation.
    ///
    /// # Errors
    ///
    /// The state cannot be read, or a model service has the conversation and its label is lost.
    pub fn fold<'m>(
        &self,
        session: &Session,
        messages: impl IntoIterator<Item = &'m Message>,
    ) -> Result<Label> {
        let scope = self.scope(session);
        let has_id = session.service_id().is_some_and(|id| !id.is_null());
        scope.check_label(has_id)?;
        let mut reader = Reader::new(&scope, session)?;
        reader.strangers(messages)?;
        let news = reader.news;
        scope.learn(news)
    }

    /// Says that the label of the conversation covers these messages. Then they change nothing when a client gives them back. Only a
    /// host that got them from this conversation may say it. It does nothing for a conversation without a label.
    ///
    /// # Errors
    ///
    /// The state cannot be read.
    pub fn remember<'m>(
        &self,
        session: &Session,
        messages: impl IntoIterator<Item = &'m Message>,
    ) -> Result<()> {
        let scope = self.scope(session);
        if !scope.has_label()? {
            return Ok(());
        }
        let mut covered = BTreeSet::new();
        for message in messages {
            covered.extend(hashes(message)?);
        }
        scope.cover(covered)
    }

    /// Reads the answer of a run. A middleware around the model can have put something into it that no reply had.
    fn read_answer(&self, session: &Session, messages: &[Message]) -> Result<()> {
        let scope = self.scope(session);
        if !scope.has_label()? {
            return Ok(());
        }
        let mut reader = Reader::new(&scope, session)?;
        for message in messages {
            own(&mut reader, message)?;
        }
        let news = reader.news;
        if news.labels.is_empty() {
            return scope.cover(news.covered);
        }
        scope.learn_more(news).map(drop)
    }

    /// Reads a summary that the stored history has now in the place of these messages. The model wrote it, or the program, from nothing but
    /// them.
    fn read_summary(
        &self,
        turn: &FinishedTurn,
        summary: &Message,
        originals: &[Arc<Message>],
    ) -> Result<()> {
        // The program decides about each message of a history itself. Without originals, nobody knows where the text comes from.
        if self.labeler.is_some() || originals.is_empty() {
            return Ok(());
        }
        // The history can be ready before this provider has read the answer.
        self.read_answer(&turn.session, &turn.answer.messages)?;
        let scope = self.scope(&turn.session);
        if !scope.has_label()? {
            return Ok(());
        }
        let mut reader = Reader::new(&scope, &turn.session)?;
        reader.strangers(originals.iter().map(|one| &**one))?;
        reader.provided(summary)?;
        let news = reader.news;
        scope.learn_more(news).map(drop)
    }
}

impl ContextProvider for SecureAgent {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        for tool in self.tools() {
            turn.add_tool(tool);
        }
        turn.add_instructions(SECURITY_INSTRUCTIONS);
        turn.add_tool_middleware(self.tracker.clone());
        if let Some(policy) = &self.policy {
            turn.add_tool_middleware(policy.clone());
        }
        turn.add_tool_gate(HostGate::new(self.tracker.clone(), self.policy.clone()));
        let secure = self.clone();
        turn.on_stored_summary(move |turn, summary, originals| {
            secure.read_summary(turn, summary, originals)
        });
        Box::pin(std::future::ready(Ok(())))
    }

    fn context_ready(&self, turn: &mut Turn, messages: &MessageList) -> Result<()> {
        let scope = self.scope(&turn.session);
        if turn.continues {
            scope.check_conversation(&turn.options)?;
        }
        let sources = Sources::new(self.labeler.clone());
        let watch = RunWatch::start(scope, sources, turn, messages)?;
        turn.add_chat_middleware(watch);
        Ok(())
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        let end = self.read_answer(&turn.session, &turn.answer.messages);
        Box::pin(std::future::ready(end))
    }

    fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
        match note {
            HostNote::Kept(messages) => self.remember(session, messages.iter().copied()),
            HostNote::Added(messages) => self.fold(session, messages.iter().copied()).map(|_| ()),
            HostNote::Closed(ids) => {
                if let Some(policy) = &self.policy {
                    policy.on_rejected(session, ids);
                }
                Ok(())
            }
            // A fact that this version does not know cannot make a label better.
            _ => Ok(()),
        }
    }
}

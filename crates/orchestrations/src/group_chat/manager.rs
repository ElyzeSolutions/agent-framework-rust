//! Who chooses the next speaker of a group chat.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{Agent, BoxFuture};
use agent_framework_workflows::{BoxError, Context};
use serde_json::Value;

use crate::TeamMember;

/// What a manager knows when it chooses the next speaker.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct GroupChatState {
    /// The number of the round, since the last input of a person. It begins with 0.
    pub current_round: usize,
    /// The participants, in the order of the program.
    pub participants: Arc<[TeamMember]>,
    /// The whole conversation.
    pub conversation: Arc<Vec<Message>>,
}

/// What happens next in a group chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupChatDecision {
    /// A participant speaks.
    Speak {
        /// Its name.
        name: String,
        /// A message only for it.
        instruction: Option<String>,
    },
    /// The conversation ends.
    End {
        /// The output of the group chat. Without a text, there is a usual one.
        message: Option<String>,
    },
}

impl GroupChatDecision {
    /// This participant speaks.
    pub fn speak(name: impl Into<String>) -> Self {
        Self::Speak {
            name: name.into(),
            instruction: None,
        }
    }

    /// The conversation ends with this text as the output.
    pub fn end(message: impl Into<String>) -> Self {
        Self::End {
            message: Some(message.into()),
        }
    }
}

/// Leads a group chat.
///
/// The workflow calls one manager for one message at a time. A manager that remembers something gives it to the checkpoints with
/// [`GroupChatManager::save`].
pub trait GroupChatManager: Send + Sync {
    /// Chooses who speaks next, after each input and each answer.
    fn next<'a>(
        &'a self,
        state: GroupChatState,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<GroupChatDecision, BoxError>>;

    /// The id of the orchestrator in the workflow, when the program does not set one.
    fn id(&self) -> Option<Arc<str>> {
        None
    }

    /// The agents that the manager asks. A server needs them to see whether two people would share something, see
    /// [`ExecutorBuilder::holds_agents`](agent_framework_workflows::ExecutorBuilder::holds_agents).
    fn agents(&self) -> Vec<Arc<dyn Agent>> {
        Vec::new()
    }

    /// Changes the new messages before the participants get them. The conversation of the manager keeps the messages as they are.
    fn share(&self, messages: Vec<Message>) -> Vec<Message> {
        messages
    }

    /// A new input of a person begins.
    fn start(&self) {}

    /// The state for a checkpoint.
    ///
    /// # Errors
    ///
    /// The state has no JSON form.
    fn save(&self) -> Result<Value> {
        Ok(Value::Null)
    }

    /// Takes the state of a checkpoint. It is `null` when [`GroupChatManager::save`] gave nothing.
    ///
    /// # Errors
    ///
    /// The state has not the form of this manager.
    fn restore(&self, state: Value) -> Result<()> {
        let _ = state;
        Ok(())
    }
}

/// Gives the turn to one participant after the other, in their order, and then begins again. It never ends the chat itself.
#[derive(Debug, Default)]
pub struct RoundRobinManager {
    next: AtomicUsize,
}

impl RoundRobinManager {
    /// Begins with the first participant.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl GroupChatManager for RoundRobinManager {
    fn next<'a>(
        &'a self,
        state: GroupChatState,
        _ctx: &'a Context,
    ) -> BoxFuture<'a, Result<GroupChatDecision, BoxError>> {
        let place = self.next.load(Ordering::Relaxed);
        // A checkpoint can come from a program with more participants.
        let place = if place < state.participants.len() {
            place
        } else {
            0
        };
        self.next.store(place + 1, Ordering::Relaxed);
        let member = state.participants.get(place);
        let end = GroupChatDecision::End { message: None };
        let decision = member.map_or(end, |one| GroupChatDecision::speak(&*one.name));
        Box::pin(std::future::ready(Ok(decision)))
    }

    fn start(&self) {
        self.next.store(0, Ordering::Relaxed);
    }

    fn save(&self) -> Result<Value> {
        Ok(self.next.load(Ordering::Relaxed).into())
    }

    fn restore(&self, state: Value) -> Result<()> {
        let next = state.as_u64().and_then(|place| usize::try_from(place).ok());
        self.next.store(next.unwrap_or(0), Ordering::Relaxed);
        Ok(())
    }
}

type Choose = dyn Fn(GroupChatState) -> BoxFuture<'static, Result<String, BoxError>> + Send + Sync;

/// A function of the program that names the next speaker.
#[derive(Clone)]
pub(super) struct Selection(Arc<Choose>);

impl Selection {
    pub(super) fn new<F, R>(choose: F) -> Self
    where
        F: Fn(GroupChatState) -> R + Send + Sync + 'static,
        R: Future<Output = Result<String, BoxError>> + Send + 'static,
    {
        Self(Arc::new(move |state| Box::pin(choose(state))))
    }
}

impl GroupChatManager for Selection {
    fn next<'a>(
        &'a self,
        state: GroupChatState,
        _ctx: &'a Context,
    ) -> BoxFuture<'a, Result<GroupChatDecision, BoxError>> {
        let choice = (self.0)(state);
        Box::pin(async move { Ok(GroupChatDecision::speak(choice.await?)) })
    }
}

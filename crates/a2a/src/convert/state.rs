//! Where a conversation with another agent stands.

use a2a::TaskState;
use agent_framework_core::Session;
use agent_framework_core::types::{ContinuationToken, Error, ErrorKind, Result};
use serde_json::{Value, json};

/// Each state at the place of its number in the protocol.
const STATES: [TaskState; 9] = [
    TaskState::Unspecified,
    TaskState::Submitted,
    TaskState::Working,
    TaskState::Completed,
    TaskState::Failed,
    TaskState::Canceled,
    TaskState::InputRequired,
    TaskState::Rejected,
    TaskState::AuthRequired,
];

/// Where a conversation with another agent stands: its context, and the last task.
///
/// The agent keeps it in the [service id](Session::service_id) of the session, in the form of the Python version.
///
/// ```
/// use agent_framework_a2a::A2ASession;
///
/// // Go on with a conversation that the other agent knows already.
/// let session = A2ASession::in_context("context-1").to_session();
/// assert_eq!(A2ASession::of(&session).context_id.as_deref(), Some("context-1"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct A2ASession {
    /// The id of the conversation at the other agent.
    pub context_id: Option<String>,
    /// The last task.
    pub task_id: Option<String>,
    /// The state of the last task.
    pub task_state: Option<TaskState>,
}

impl A2ASession {
    /// A conversation that the other agent knows already.
    pub fn in_context(context_id: impl Into<String>) -> Self {
        Self {
            context_id: Some(context_id.into()),
            ..Self::default()
        }
    }

    /// Reads the state of a session. A service id of another kind of agent counts as no state.
    #[must_use]
    pub fn of(session: &Session) -> Self {
        let id = session.service_id();
        match &id {
            Some(Value::String(context_id)) => Self::in_context(context_id),
            Some(Value::Object(fields)) => {
                let text = |name: &str| fields.get(name).and_then(Value::as_str).map(str::to_owned);
                Self {
                    context_id: text("context_id"),
                    task_id: text("task_id"),
                    task_state: fields.get("task_state").and_then(read_state),
                }
            }
            _ => Self::default(),
        }
    }

    /// Writes the state into a session. Without a context the session loses its service id.
    pub fn save(&self, session: &Session) {
        let state = self.task_state.as_ref().map(number);
        let value = self.context_id.as_ref().map(|context_id| {
            json!({"context_id": context_id, "task_id": self.task_id, "task_state": state})
        });
        session.set_service_id(value);
    }

    /// A new session with this state.
    #[must_use]
    pub fn to_session(&self) -> Session {
        let session = Session::new();
        self.save(&session);
        session
    }
}

fn number(state: &TaskState) -> usize {
    let place = STATES.iter().position(|known| known == state);
    place.unwrap_or_default()
}

/// A number is the form of Python. A name is the form of the protocol in JSON.
fn read_state(value: &Value) -> Option<TaskState> {
    if let Some(number) = value.as_u64() {
        return STATES.get(usize::try_from(number).ok()?).cloned();
    }
    serde_json::from_value(value.clone()).ok()
}

/// Names a task that still works, so that a later run can go on with it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TaskToken {
    /// The task.
    pub task_id: String,
    /// The conversation of the task.
    pub context_id: String,
}

impl TaskToken {
    /// The name of a task.
    #[must_use]
    pub fn new(task_id: impl Into<String>, context_id: impl Into<String>) -> Self {
        Self {
            task_id: task_id.into(),
            context_id: context_id.into(),
        }
    }
}

impl From<TaskToken> for ContinuationToken {
    fn from(token: TaskToken) -> Self {
        let mut fields = Self::default();
        let mut add = |name: &str, value: String| fields.0.insert(name.to_owned(), value.into());
        add("task_id", token.task_id);
        add("context_id", token.context_id);
        fields
    }
}

impl TryFrom<&ContinuationToken> for TaskToken {
    type Error = Error;

    fn try_from(token: &ContinuationToken) -> Result<Self> {
        let text = |name: &str| token.0.get(name).and_then(Value::as_str);
        let task_id = text("task_id").filter(|id| !id.is_empty());
        let task_id = task_id.ok_or_else(|| {
            let message = "The continuation token names no task of an A2A agent.";
            Error::new(ErrorKind::AgentInvalidRequest, message)
        })?;
        Ok(Self {
            task_id: task_id.to_owned(),
            context_id: text("context_id").unwrap_or_default().to_owned(),
        })
    }
}

//! What stays when a run fails, so that no tool runs a second time.
//!
//! - `start`: before a run, what failed runs left comes back, and an input that is there already does not come a second time.
//! - `record`: the places where a run writes into the session. `settlement` is the record itself, `digest` has its marks.
//! - `open_batch`: the calls that run now, for a program that crashes and a reader that drops the stream.
//! - `abort`: gives each call of a stopped batch a result.
//! - `each_call`: chat middleware that loads and saves the history around each model call. `sent` finds what is new in a request.
//! - `gate`: holds saves back until a check allowed the output. `answer` has what the saves write, and changes it after a check.
//!   `held_turn` is what waits, as history for the next run behind the gate.
//! - `stopped`: the question and the half answer of a run that a person stopped. `cut` takes the part that a service accepts.
//! - `taken`: late messages that a run took, until an answer carries them.
//! - `settle`: sends results to a conversation that the service keeps.

mod abort;
mod answer;
mod cut;
mod digest;
mod each_call;
mod gate;
mod held_turn;
mod open_batch;
mod record;
mod sent;
mod settle;
mod settlement;
mod start;
mod stopped;
mod taken;

use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_core::types::{ChatResponse, Content, ContentKind, Message, Role};
use serde_json::Value;

use crate::run::Run;

pub use answer::HeldAnswer;
pub(crate) use digest::Counted;
pub use digest::RequestKeys;
pub use each_call::{CallHistory, NamedMessages, SaveEachCall, SavedCall};
pub use gate::{HeldSaves, SaveGate};
pub use held_turn::HeldTurn;
pub(crate) use record::Kept;
pub(crate) use settle::has_waiting;
pub use start::{RunInput, held_run_saved, run_saved};
pub(crate) use stopped::Unfinished;
pub use stopped::{STOPPED_ANSWER, StoppedRun, is_stopped_by_person, stopped_messages};
pub(crate) use taken::left as left_messages;

/// The conversation id that says: the history of the program has this answer. The loop then sends only new messages.
///
/// A history that saves after each model call puts it into the answer. It never goes to the caller, to a session or to a service.
pub const LOCAL_HISTORY_CONVERSATION: &str = "agent_framework_local_history_persistence";

/// The mark on a result that a client made itself, for example the answer to an empty call.
const LOCAL_RESULT: &str = "agent_framework.local_tool_result";

/// The messages of an answer that the next model call needs.
///
/// Without a conversation id it needs all. With one, the service has the calls, so it needs the new results and the results that the
/// client made itself.
pub(crate) fn next_input(response: &ChatResponse, messages: &[Arc<Message>]) -> Vec<Arc<Message>> {
    if response.conversation_id.is_none() {
        return messages.to_vec();
    }
    let Some((last, before)) = messages.split_last() else {
        return Vec::new();
    };
    let is_local = |content: &&Content| {
        matches!(
            content.kind,
            ContentKind::FunctionResult(_)
                | ContentKind::ShellResult(_)
                | ContentKind::ComputerResult(_)
        ) && content.additional_properties.get(LOCAL_RESULT) == Some(&Value::Bool(true))
    };
    let local = crate::contents::all(before).filter(is_local);
    let local: Vec<Content> = local.cloned().collect();
    let local = (!local.is_empty()).then(|| Arc::new(Message::tool(local)));
    // The model wrote the last message itself when no tool ran.
    let last = (last.role != Role::ASSISTANT).then(|| Arc::clone(last));
    local.into_iter().chain(last).collect()
}

impl Run {
    /// The next request continues the conversation of this answer. An answer without a conversation id changes nothing.
    pub(crate) fn follow_service(&mut self, response: &ChatResponse) {
        if response.continuation_token.is_none() {
            // The work behind the token is finished. A request with it would get the same answer again, and not send the results.
            self.options.continuation_token = None;
        }
        let Some(id) = &response.conversation_id else {
            return;
        };
        self.options.conversation_id = Some(id.clone());
        if id != LOCAL_HISTORY_CONVERSATION
            && let Some(session) = self.setup.session()
        {
            Session::set_service_id(session, Some(Value::from(id.as_str())));
        }
    }

    /// The conversation that the service keeps.
    pub(crate) fn service_conversation(&self) -> Option<&str> {
        let id = self.options.conversation_id.as_deref();
        id.filter(|id| *id != LOCAL_HISTORY_CONVERSATION)
    }
}

//! What stays when a run fails, so that no tool runs a second time.
//!
//! - `settle` sends results to a conversation that the service keeps. It works.
//! - `abort` gives each call of a stopped batch a result. It works.
//! - `record` has the places where the session gets the record of a run. They do nothing yet: the recovery part fills them.

mod abort;
mod record;
mod settle;

use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_core::types::{ChatResponse, Content, ContentKind, Message};
use serde_json::Value;

use crate::run::Run;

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
    local.into_iter().chain([Arc::clone(last)]).collect()
}

impl Run {
    /// The next request continues the conversation of this answer. An answer without a conversation id changes nothing.
    pub(crate) fn follow_service(&mut self, response: &ChatResponse) {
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

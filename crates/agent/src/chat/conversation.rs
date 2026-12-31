//! Who keeps the conversation, and how a run continues it.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ChatOptions, ClientInfo, Session};
use agent_framework_engine::{HistoryOwner, LOCAL_HISTORY_CONVERSATION};
use serde_json::Value;

/// The name of the option for the token in the facts of a client.
const TOKEN: &str = "continuation_token";

/// What a run knows about its conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Conversation {
    /// The model service keeps the messages of this run.
    pub(super) service_keeps: bool,
    /// The run goes on with something that the service has.
    pub(super) continues: bool,
}

impl Conversation {
    /// Who keeps the history, for the loop.
    pub(super) fn owner(self) -> HistoryOwner {
        if self.service_keeps {
            HistoryOwner::Unknown
        } else {
            HistoryOwner::Program
        }
    }

    /// Decides it, and leaves exactly one way to continue in the options.
    ///
    /// The order is: a continuation token, the id in the session, the id in the options, another option of the client.
    pub(super) fn settle(
        options: &mut ChatOptions,
        session: Option<&Session>,
        client: &ClientInfo,
    ) -> Result<Self> {
        let of_session = match session.and_then(Session::service_id) {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) => Some(id),
            Some(_) => {
                let text = "This agent expects a string service_session_id for provider conversation continuation. Received a structured service_session_id; use a compatible agent/session shape for this provider.";
                return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
            }
        };
        let id = of_session.or_else(|| options.conversation_id.take());
        // The marker of a local history is no conversation. A caller can bring it back by mistake.
        let id = id.filter(|id| !id.is_empty() && id != LOCAL_HISTORY_CONVERSATION);
        let has_token =
            client.continuation_options.contains(&TOKEN) && options.continuation_token.is_some();
        if has_token || id.is_some() {
            for name in client.continuation_options {
                options.extra.remove(*name);
            }
        }
        options.conversation_id = id.filter(|_| !has_token);
        let has_other = client.continuation_options.iter().any(|name| {
            let value = options.extra.get(*name);
            value.is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
        });
        Ok(Self {
            service_keeps: options.store.unwrap_or(client.stores_by_default),
            continues: has_token || options.conversation_id.is_some() || has_other,
        })
    }
}

//! What a caller sent beside the message.

use std::collections::{HashMap, HashSet};
use std::fmt;

use a2a::SendMessageConfiguration;
use agent_framework_core::Values;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

use crate::FORWARDED;

/// Names that belong to the framework in the Python version. A caller could change with them how the agent runs.
const RESERVED: [&str; 9] = [
    "messages",
    "stream",
    "options",
    "session",
    "middleware",
    "compaction_strategy",
    "tokenizer",
    "function_invocation_kwargs",
    "client_kwargs",
];

/// What a run knows of the request. A tool or a middleware finds it by its type in the [`Values`] of the run.
///
/// Another program wrote the metadata and the configuration. Do not trust them.
#[derive(Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct A2ARequest {
    /// Who asks, when the server keeps callers apart: see
    /// [`isolate_by`](super::A2AServerBuilder::isolate_by). This one the server found out itself.
    pub caller: Option<String>,
    /// The id of the conversation.
    pub context_id: String,
    /// The id of the task. A message without a task has none.
    pub task_id: Option<String>,
    /// The metadata of the request.
    pub metadata: JsonMap,
    /// How the caller wants the answer.
    pub configuration: Option<SendMessageConfiguration>,
}

impl fmt::Debug for A2ARequest {
    /// The metadata and the configuration can have secrets of the caller.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("A2ARequest")
            .field("context_id", &self.context_id)
            .field("task_id", &self.task_id)
            .finish_non_exhaustive()
    }
}

/// The names of the values that a caller may set. Without names it can set none.
#[derive(Debug, Clone, Default)]
pub(super) struct Accepted {
    pub tool_values: HashSet<String>,
    pub client_values: HashSet<String>,
}

impl Accepted {
    /// Refuses names that the framework needs itself.
    pub(super) fn check(&self) -> Result<()> {
        for (list, names) in [
            ("accept_tool_values", &self.tool_values),
            ("accept_client_values", &self.client_values),
        ] {
            let is_reserved =
                |name: &&String| RESERVED.contains(&name.as_str()) || name.starts_with('_');
            let mut reserved: Vec<_> = names.iter().filter(is_reserved).cloned().collect();
            if !reserved.is_empty() {
                reserved.sort_unstable();
                let names = reserved.join(", ");
                let text = format!("{list} cannot contain framework-owned names: {names}.");
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
        }
        Ok(())
    }

    /// The values that the caller sent and may set. Each group has its own list. When both have the same name, the one for the tools
    /// counts, because a run has only one list.
    pub(super) fn values(&self, metadata: Option<&HashMap<String, Value>>) -> Values {
        let mut values = Values::new();
        let forwarded = metadata.and_then(|metadata| metadata.get(FORWARDED));
        for (group, names) in [
            ("client_kwargs", &self.client_values),
            ("function_invocation_kwargs", &self.tool_values),
        ] {
            let sent = forwarded.and_then(|all| all.get(group)?.as_object());
            let accepted = sent.into_iter().flatten();
            let accepted = accepted.filter(|(name, _)| names.contains(*name));
            let accepted = accepted.map(|(name, value)| (name.clone(), value.clone()));
            values.all_json_mut().extend(accepted);
        }
        values
    }
}

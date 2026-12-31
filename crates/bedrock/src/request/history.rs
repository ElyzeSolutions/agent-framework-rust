//! Earlier calls of tools and their results.

use std::collections::{HashSet, VecDeque};

use agent_framework_core::types::{FunctionCall, FunctionResult};
use serde_json::{Value, json};

use super::results;
use crate::object;

/// The longest id that the service takes.
const LONGEST_ID: usize = 64;

/// Calls that wait for their result.
#[derive(Default)]
pub(super) struct Pending {
    calls: VecDeque<Known>,
    /// The ids that the service has for them.
    taken: HashSet<String>,
    /// All calls of the conversation so far.
    count: usize,
}

/// One call that waits.
pub(super) struct Known {
    /// The id in the conversation.
    id: String,
    /// The id for the service.
    sent: String,
    name: String,
}

impl Pending {
    /// Adds a call and gives the id for the service.
    ///
    /// The id of another service can have letters that this one refuses. The new one comes from the place of the call, so the next
    /// request has it again and the prompt cache stays good.
    pub(super) fn open(&mut self, call: &FunctionCall) -> String {
        self.count += 1;
        // Two open calls with one id would be an error too.
        let sent = if is_valid(&call.call_id) && !self.taken.contains(&call.call_id) {
            call.call_id.clone()
        } else {
            self.new_id()
        };
        self.taken.insert(sent.clone());
        self.calls.push_back(Known {
            id: call.call_id.clone(),
            sent: sent.clone(),
            name: call.name.clone(),
        });
        sent
    }

    /// An id that no open call has. It depends only on the calls before this one, because a later request must have it again.
    fn new_id(&self) -> String {
        let first = format!("tool-call-{}", self.count);
        // An open call can have this very id from its own service.
        let others = (2_u64..).map(|number| format!("{first}-{number}"));
        let mut all = std::iter::once(first.clone()).chain(others);
        all.find(|id| !self.taken.contains(id)).unwrap_or(first)
    }

    /// Takes the call of a result. A result without an id belongs to the oldest call.
    pub(super) fn close(&mut self, id: &str) -> Option<Known> {
        let known = if id.is_empty() {
            self.calls.pop_front()
        } else {
            let place = self.calls.iter().position(|call| call.id == id)?;
            self.calls.remove(place)
        }?;
        self.taken.remove(&known.sent);
        Some(known)
    }

    pub(super) fn len(&self) -> usize {
        self.calls.len()
    }

    /// Leaves out the oldest calls.
    pub(super) fn forget(&mut self, count: usize) {
        for call in self.calls.drain(..count.min(self.calls.len())) {
            self.taken.remove(&call.sent);
        }
    }

    pub(super) fn clear(&mut self) {
        self.calls.clear();
        self.taken.clear();
    }
}

fn is_valid(id: &str) -> bool {
    let is_good = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    !id.is_empty() && id.len() <= LONGEST_ID && id.bytes().all(is_good)
}

pub(super) fn call(call: &FunctionCall, id: &str) -> Value {
    let call = object([
        ("toolUseId", id.into()),
        ("name", call.name.as_str().into()),
        ("input", call.arguments_map().into()),
    ]);
    object([("toolUse", call)])
}

pub(super) fn result(result: &FunctionResult, call: &Known) -> Value {
    // The text of an exception can have secrets of the program, so only the status says that there is one.
    let status = if result.exception.is_some() {
        "error"
    } else {
        "success"
    };
    let result = object([
        ("toolUseId", call.sent.as_str().into()),
        ("content", results::blocks(result).into()),
        ("status", status.into()),
    ]);
    object([("toolResult", result)])
}

pub(super) fn call_text(call: &FunctionCall) -> Value {
    let arguments = Value::Object(call.arguments_map());
    json!({"text": format!("[Call of the tool {}: {arguments}]", call.name)})
}

pub(super) fn result_text(result: &FunctionResult, call: &Known) -> Value {
    let text = results::text(result);
    json!({"text": format!("[Result of the tool {}: {text}]", call.name)})
}

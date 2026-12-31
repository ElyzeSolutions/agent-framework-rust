//! Makes the stored conversation out of the events of a run.

use std::collections::{BTreeSet, HashMap, HashSet};

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use super::ThreadSnapshot;
use crate::ids::new_id;
use crate::json::first_text;
use crate::messages::{
    HOST_PAYLOAD, MAX_HOST_HISTORY_BYTES, MCP_RESULT, MODEL_CONTENT, messages_to_snapshot,
    stored_form, within_limit,
};
use crate::protocol::{Event, EventKind, Outcome};

/// Reads the events of a run and gives the [`ThreadSnapshot`] at its end.
///
/// A run of an agent knows its messages. A workflow does not: several executors write at the same time, and the author can
/// send events of his own. So this builder reads what the screen gets. The messages stay in the order in which they began.
#[derive(Default)]
pub struct SnapshotBuilder {
    messages: Vec<JsonMap>,
    ids: HashSet<String>,
    /// The messages of the last `MESSAGES_SNAPSHOT`. They win over all others.
    sent: Option<Vec<JsonMap>>,
    text: Option<OpenMessage>,
    reasoning: Option<OpenMessage>,
    /// The place of the message that takes the next call.
    calls: Option<usize>,
    /// The place of each call: its message, and its number in it.
    places: HashMap<String, (usize, usize)>,
    /// The place of the last reasoning with an id.
    thoughts: HashMap<String, usize>,
    /// Reasoning without a text. Its protected value can still come.
    empty: BTreeSet<usize>,
    state: Option<JsonMap>,
    interrupt: Option<Vec<JsonMap>>,
}

struct OpenMessage {
    id: String,
    role: String,
    text: String,
    protected: Option<String>,
}

impl OpenMessage {
    fn new(id: &str, role: &str) -> Self {
        Self {
            id: id.to_owned(),
            role: role.to_owned(),
            text: String::new(),
            protected: None,
        }
    }

    fn into_message(self) -> JsonMap {
        let mut message = object(json!({"id": self.id, "role": self.role, "content": self.text}));
        if let Some(value) = self.protected {
            message.insert(ENCRYPTED.to_owned(), value.into());
        }
        message
    }
}

const ENCRYPTED: &str = "encryptedValue";

fn object(value: Value) -> JsonMap {
    match value {
        Value::Object(fields) => fields,
        _ => JsonMap::new(),
    }
}

impl std::fmt::Debug for SnapshotBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapshotBuilder")
            .field("messages", &self.messages.len())
            .finish_non_exhaustive()
    }
}

impl SnapshotBuilder {
    /// Starts with the conversation before the run.
    ///
    /// # Errors
    ///
    /// A medium in a message has a media type that is not a text.
    pub fn new(before: Vec<JsonMap>) -> Result<Self> {
        let mut builder = Self::default();
        builder.extend(messages_to_snapshot(before)?);
        Ok(builder)
    }

    /// The state for a run that sends none.
    #[must_use]
    pub fn state(mut self, state: JsonMap) -> Self {
        self.state = Some(state).filter(|state| !state.is_empty());
        self
    }

    /// Adds messages in the form of the store.
    pub(crate) fn extend(&mut self, messages: Vec<JsonMap>) {
        for message in messages {
            self.add(message);
        }
    }

    /// The messages until now, without the ones that are still open.
    #[cfg_attr(
        not(feature = "workflows"),
        expect(dead_code, reason = "only workflows read it")
    )]
    pub(crate) fn messages(&self) -> &[JsonMap] {
        &self.messages
    }

    /// Reads one event.
    pub fn observe(&mut self, event: &Event) {
        match &event.kind {
            EventKind::StateSnapshot {
                snapshot: Value::Object(state),
            } => self.state = Some(state.clone()),
            EventKind::MessagesSnapshot { messages } => {
                match messages_to_snapshot(messages.clone()) {
                    Ok(messages) => self.sent = Some(messages),
                    Err(error) => {
                        tracing::warn!(error = %log_text(&error), "a MESSAGES_SNAPSHOT with a broken medium is not stored");
                    }
                }
            }
            EventKind::RunFinished { outcome, .. } => {
                if let Some(Outcome::Interrupt { interrupts }) = outcome {
                    let read = interrupts
                        .iter()
                        .filter_map(|it| serde_json::to_value(it).ok());
                    self.interrupt = Some(read.map(object).collect());
                }
            }
            _ if self.sent.is_some() => {}
            _ => self.observe_message(event),
        }
    }

    fn observe_message(&mut self, event: &Event) {
        match &event.kind {
            EventKind::TextMessageStart {
                message_id, role, ..
            } => {
                self.close_reasoning();
                self.close_text();
                self.text = Some(OpenMessage::new(message_id, role));
            }
            EventKind::TextMessageContent { message_id, delta } => {
                if self.text.as_ref().is_none_or(|open| open.id != *message_id) {
                    self.close_reasoning();
                    self.close_text();
                }
                let new = || OpenMessage::new(message_id, "assistant");
                self.text.get_or_insert_with(new).text.push_str(delta);
            }
            EventKind::TextMessageEnd { message_id } => {
                if self
                    .text
                    .as_ref()
                    .is_some_and(|open| open.id == *message_id)
                {
                    self.close_text();
                }
            }
            EventKind::ToolCallStart {
                tool_call_id,
                tool_call_name,
                parent_message_id,
            } => self.start_call(tool_call_id, tool_call_name, parent_message_id.as_deref()),
            EventKind::ToolCallArgs {
                tool_call_id,
                delta,
            } => self.add_arguments(tool_call_id, delta),
            EventKind::ToolCallResult { .. } => self.add_result(event),
            _ => self.observe_reasoning(&event.kind),
        }
    }

    fn observe_reasoning(&mut self, event: &EventKind) {
        match event {
            EventKind::ReasoningStart { .. } => {
                self.close_reasoning();
                self.close_text();
            }
            EventKind::ReasoningMessageStart { message_id, .. } => {
                self.open_reasoning(message_id);
            }
            EventKind::ReasoningMessageContent { message_id, delta } => {
                self.open_reasoning(message_id).text.push_str(delta);
            }
            // The end of the message is not the end of the block: the protected value can come after it.
            EventKind::ReasoningEnd { message_id } => {
                let open = self.reasoning.as_ref();
                if open.is_some_and(|open| open.id == *message_id) {
                    self.close_reasoning();
                }
            }
            EventKind::ReasoningEncryptedValue {
                subtype,
                entity_id,
                encrypted_value,
            } if subtype == "message" => self.protect(entity_id, encrypted_value),
            _ => {}
        }
    }

    /// The reasoning with this id. It stays open when it is the open one.
    fn open_reasoning(&mut self, id: &str) -> &mut OpenMessage {
        if self.reasoning.as_ref().is_none_or(|open| open.id != id) {
            self.close_reasoning();
            self.close_text();
        }
        self.reasoning
            .get_or_insert_with(|| OpenMessage::new(id, "reasoning"))
    }

    fn protect(&mut self, id: &str, value: &str) {
        if let Some(open) = self.reasoning.as_mut().filter(|open| open.id == id) {
            open.protected = Some(value.to_owned());
        } else if let Some(place) = self.thoughts.get(id)
            && let Some(message) = self.messages.get_mut(*place)
        {
            message.insert(ENCRYPTED.to_owned(), value.into());
            if !value.is_empty() {
                self.empty.remove(place);
            }
        }
    }

    fn start_call(&mut self, id: &str, name: &str, parent: Option<&str>) {
        self.close_reasoning();
        if let Some(open) = &mut self.text
            && parent == Some(open.id.as_str())
            && !open.text.is_empty()
        {
            // The text and the calls become two messages, so they need two ids.
            open.id = new_id();
        }
        self.close_text();
        let group = self.calls.filter(|place| {
            let message = self.messages.get(*place);
            let id = message.and_then(|message| first_text(message, &["id"]));
            parent.is_none() || parent == id.as_deref()
        });
        let place = group.unwrap_or_else(|| {
            let id = parent.map_or_else(new_id, str::to_owned);
            self.add(object(
                json!({"id": id, "role": "assistant", "tool_calls": []}),
            ))
        });
        self.calls = Some(place);
        let message = self.messages.get_mut(place);
        if let Some(Value::Array(calls)) = message.and_then(|it| it.get_mut("tool_calls")) {
            self.places.insert(id.to_owned(), (place, calls.len()));
            calls.push(json!({
                "id": id, "type": "function", "function": {"name": name, "arguments": ""},
            }));
        }
    }

    fn add_arguments(&mut self, id: &str, delta: &str) {
        let Some((place, number)) = self.places.get(id) else {
            return;
        };
        let message = self.messages.get_mut(*place);
        let call = message.and_then(|message| message.get_mut("tool_calls")?.get_mut(*number));
        let arguments = call.and_then(|call| call.get_mut("function")?.get_mut("arguments"));
        if let Some(Value::String(arguments)) = arguments {
            arguments.push_str(delta);
        }
    }

    fn add_result(&mut self, event: &Event) {
        let EventKind::ToolCallResult {
            message_id,
            tool_call_id,
            content,
            ..
        } = &event.kind
        else {
            return;
        };
        self.close_reasoning();
        let mut message = object(json!({
            "id": message_id, "role": "tool", "toolCallId": tool_call_id, "content": content,
        }));
        if event.extra.get(MCP_RESULT) == Some(&Value::Bool(true)) {
            let unavailable = || json!([{"type": "text", "text": "Tool result unavailable."}]);
            let host = event.extra.get(HOST_PAYLOAD).unwrap_or(content);
            let model = event.extra.get(MODEL_CONTENT).cloned();
            message.insert(MCP_RESULT.to_owned(), true.into());
            message.insert(HOST_PAYLOAD.to_owned(), host.clone());
            message.insert(MODEL_CONTENT.to_owned(), model.unwrap_or_else(unavailable));
        }
        self.add(message);
        // The next call begins a new message, so each result stays next to its call.
        self.calls = None;
    }

    fn close_text(&mut self) {
        let Some(mut open) = self.text.take().filter(|open| !open.text.is_empty()) else {
            return;
        };
        // The same text message can go on after reasoning. Its second part is a message of its own.
        if self.ids.contains(&open.id) {
            open.id = new_id();
        }
        self.add(open.into_message());
        self.calls = None;
    }

    fn close_reasoning(&mut self) {
        let Some(open) = self.reasoning.take() else {
            return;
        };
        let is_empty = open.text.is_empty() && open.protected.as_ref().is_none_or(String::is_empty);
        let place = self.add(open.into_message());
        if is_empty {
            self.empty.insert(place);
        }
    }

    /// Adds a message and gives its place.
    fn add(&mut self, message: JsonMap) -> usize {
        let place = self.messages.len();
        if let Some(id) = first_text(&message, &["id"]) {
            if message.get("role").is_some_and(|role| role == "reasoning") {
                self.thoughts.insert(id.clone(), place);
            }
            self.ids.insert(id);
        }
        self.messages.push(message);
        place
    }

    /// The conversation until now.
    pub fn build(&mut self) -> ThreadSnapshot {
        self.close_reasoning();
        self.close_text();
        let messages = self.sent.clone().unwrap_or_else(|| {
            let all = self.messages.iter().enumerate();
            let kept = all.filter(|(place, _)| !self.empty.contains(place));
            kept.map(|(_, message)| message.clone()).collect()
        });
        ThreadSnapshot {
            messages: within_limit(stored_form(messages), MAX_HOST_HISTORY_BYTES),
            state: self.state.clone(),
            interrupt: self.interrupt.clone(),
            session_state: None,
        }
    }
}

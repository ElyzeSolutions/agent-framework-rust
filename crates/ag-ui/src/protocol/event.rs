//! What the server tells the screen while an agent runs.

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::Value;

use super::Interrupt;

/// One event.
///
/// `extra` has the fields that all events can have (`timestamp`, `rawEvent`, `metadata`, `subagentRunId`) and those that
/// this version does not know. They are kept as they came.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Event {
    /// What happened.
    pub kind: EventKind,
    /// The other fields.
    pub extra: JsonMap,
}

/// What an [`Event`] says. The names are those of the protocol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
#[non_exhaustive]
pub enum EventKind {
    /// A text message begins.
    TextMessageStart {
        /// The id of the message.
        message_id: String,
        /// Who writes.
        #[serde(default = "assistant")]
        role: String,
        /// The name of the author.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// A piece of the text.
    TextMessageContent {
        /// The id of the message.
        message_id: String,
        /// The new letters.
        delta: String,
    },
    /// The text message is complete.
    TextMessageEnd {
        /// The id of the message.
        message_id: String,
    },
    /// Start, piece and end of a text in one event.
    TextMessageChunk {
        /// The id of the message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
        /// Who writes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        /// The new letters.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
        /// The name of the author.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// The model calls a tool.
    ToolCallStart {
        /// The id of the call.
        tool_call_id: String,
        /// The name of the tool.
        tool_call_name: String,
        /// The message that the call belongs to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_message_id: Option<String>,
    },
    /// A piece of the arguments.
    ToolCallArgs {
        /// The id of the call.
        tool_call_id: String,
        /// The new letters of the JSON.
        delta: String,
    },
    /// The arguments are complete.
    ToolCallEnd {
        /// The id of the call.
        tool_call_id: String,
    },
    /// Start, piece and end of a call in one event.
    ToolCallChunk {
        /// The id of the call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_call_id: Option<String>,
        /// The name of the tool.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_call_name: Option<String>,
        /// The message that the call belongs to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_message_id: Option<String>,
        /// The new letters of the JSON.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
    },
    /// A tool answered.
    ToolCallResult {
        /// The id of the message with the result.
        message_id: String,
        /// The id of the call.
        tool_call_id: String,
        /// The result: a text, or a list of parts.
        content: Value,
        /// Always `tool`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// The whole state.
    StateSnapshot {
        /// The state.
        snapshot: Value,
    },
    /// A change of the state.
    StateDelta {
        /// The steps of a JSON Patch (RFC 6902).
        delta: Vec<Value>,
    },
    /// All messages of the conversation.
    MessagesSnapshot {
        /// The messages.
        messages: Vec<JsonMap>,
    },
    /// The whole state of an activity.
    ActivitySnapshot {
        /// The id of the message that shows the activity.
        message_id: String,
        /// What kind of activity it is.
        activity_type: String,
        /// The state of the activity.
        content: Value,
        /// Replace an activity that is there. Without a value: yes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replace: Option<bool>,
    },
    /// A change of an activity.
    ActivityDelta {
        /// The id of the message that shows the activity.
        message_id: String,
        /// What kind of activity it is.
        activity_type: String,
        /// The steps of a JSON Patch (RFC 6902).
        patch: Vec<Value>,
    },
    /// An event of another system.
    Raw {
        /// The event.
        event: Value,
        /// Where it comes from.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
    },
    /// An event that the two sides agreed on.
    Custom {
        /// The name of the event.
        name: String,
        /// What it says.
        #[serde(default)]
        value: Value,
    },
    /// The run begins.
    RunStarted {
        /// The conversation.
        thread_id: String,
        /// The run.
        run_id: String,
        /// The run that started this one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_run_id: Option<String>,
        /// What the run got.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<Value>,
    },
    /// The run ends.
    RunFinished {
        /// The conversation.
        thread_id: String,
        /// The run.
        run_id: String,
        /// What the run gives back.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<Value>,
        /// How the run ended.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outcome: Option<Outcome>,
    },
    /// The run failed.
    RunError {
        /// A text for the person.
        message: String,
        /// A name of the error for programs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
    /// A step begins.
    StepStarted {
        /// The name of the step.
        step_name: String,
    },
    /// A step ends.
    StepFinished {
        /// The name of the step.
        step_name: String,
    },
    /// The model begins to think.
    ReasoningStart {
        /// The id of the reasoning.
        message_id: String,
    },
    /// A text of the reasoning begins.
    ReasoningMessageStart {
        /// The id of the reasoning.
        message_id: String,
        /// Always `reasoning`.
        #[serde(default = "reasoning")]
        role: String,
    },
    /// A piece of the reasoning.
    ReasoningMessageContent {
        /// The id of the reasoning.
        message_id: String,
        /// The new letters.
        delta: String,
    },
    /// A text of the reasoning is complete.
    ReasoningMessageEnd {
        /// The id of the reasoning.
        message_id: String,
    },
    /// Start, piece and end of a reasoning text in one event.
    ReasoningMessageChunk {
        /// The id of the reasoning.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
        /// The new letters.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
    },
    /// The model stops to think.
    ReasoningEnd {
        /// The id of the reasoning.
        message_id: String,
    },
    /// Data of the reasoning that only the provider can read.
    ReasoningEncryptedValue {
        /// What the data belongs to: `message` or `tool-call`.
        subtype: String,
        /// The id of the message or of the call.
        entity_id: String,
        /// The data.
        encrypted_value: String,
    },
    /// An event of a newer protocol, with all its fields.
    #[serde(skip)]
    Other(JsonMap),
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
#[non_exhaustive]
pub enum Outcome {
    /// The work is done.
    Success {
        /// Calls that a tool of the client must answer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pending_tool_call_ids: Option<Vec<String>>,
    },
    /// The run waits for a person.
    Interrupt {
        /// What the person must decide.
        interrupts: Vec<Interrupt>,
    },
    /// Somebody stopped the run.
    Cancelled {},
}

/// The names of the types above.
const NAMES: [&str; 28] = [
    "TEXT_MESSAGE_START",
    "TEXT_MESSAGE_CONTENT",
    "TEXT_MESSAGE_END",
    "TEXT_MESSAGE_CHUNK",
    "TOOL_CALL_START",
    "TOOL_CALL_ARGS",
    "TOOL_CALL_END",
    "TOOL_CALL_CHUNK",
    "TOOL_CALL_RESULT",
    "STATE_SNAPSHOT",
    "STATE_DELTA",
    "MESSAGES_SNAPSHOT",
    "ACTIVITY_SNAPSHOT",
    "ACTIVITY_DELTA",
    "RAW",
    "CUSTOM",
    "RUN_STARTED",
    "RUN_FINISHED",
    "RUN_ERROR",
    "STEP_STARTED",
    "STEP_FINISHED",
    "REASONING_START",
    "REASONING_MESSAGE_START",
    "REASONING_MESSAGE_CONTENT",
    "REASONING_MESSAGE_END",
    "REASONING_MESSAGE_CHUNK",
    "REASONING_END",
    "REASONING_ENCRYPTED_VALUE",
];

fn assistant() -> String {
    "assistant".to_owned()
}

fn reasoning() -> String {
    "reasoning".to_owned()
}

impl Event {
    /// Reads an event.
    ///
    /// # Errors
    ///
    /// The event has no type, or a field that its type needs is absent or wrong.
    pub fn from_json(mut json: JsonMap) -> Result<Self> {
        let Some(Value::String(name)) = json.get("type") else {
            return Err(wrong("the event has no type"));
        };
        if !NAMES.contains(&name.as_str()) {
            return Ok(EventKind::Other(json).into());
        }
        let kind = EventKind::deserialize(Value::Object(json.clone()))
            .map_err(|error| wrong("a field is absent or wrong").with_source(error))?;
        for known in kind.to_json().keys() {
            json.remove(known);
        }
        json.retain(|_, value| !value.is_null());
        Ok(Self { kind, extra: json })
    }

    /// Is this the last event of a run?
    pub(crate) const fn is_run_end(&self) -> bool {
        matches!(
            self.kind,
            EventKind::RunFinished { .. } | EventKind::RunError { .. }
        )
    }

    /// The event as JSON. A field without a value is left out.
    #[must_use]
    pub fn to_json(&self) -> JsonMap {
        let mut json = self.kind.to_json();
        for (name, value) in &self.extra {
            json.entry(name).or_insert_with(|| value.clone());
        }
        json
    }

    /// The name of the type, for example `RUN_STARTED`. An event without a name gives an empty text.
    #[must_use]
    pub fn type_name(&self) -> &str {
        self.kind.name()
    }
}

impl EventKind {
    fn name(&self) -> &str {
        match self {
            Self::TextMessageStart { .. } => "TEXT_MESSAGE_START",
            Self::TextMessageContent { .. } => "TEXT_MESSAGE_CONTENT",
            Self::TextMessageEnd { .. } => "TEXT_MESSAGE_END",
            Self::TextMessageChunk { .. } => "TEXT_MESSAGE_CHUNK",
            Self::ToolCallStart { .. } => "TOOL_CALL_START",
            Self::ToolCallArgs { .. } => "TOOL_CALL_ARGS",
            Self::ToolCallEnd { .. } => "TOOL_CALL_END",
            Self::ToolCallChunk { .. } => "TOOL_CALL_CHUNK",
            Self::ToolCallResult { .. } => "TOOL_CALL_RESULT",
            Self::StateSnapshot { .. } => "STATE_SNAPSHOT",
            Self::StateDelta { .. } => "STATE_DELTA",
            Self::MessagesSnapshot { .. } => "MESSAGES_SNAPSHOT",
            Self::ActivitySnapshot { .. } => "ACTIVITY_SNAPSHOT",
            Self::ActivityDelta { .. } => "ACTIVITY_DELTA",
            Self::Raw { .. } => "RAW",
            Self::Custom { .. } => "CUSTOM",
            Self::RunStarted { .. } => "RUN_STARTED",
            Self::RunFinished { .. } => "RUN_FINISHED",
            Self::RunError { .. } => "RUN_ERROR",
            Self::StepStarted { .. } => "STEP_STARTED",
            Self::StepFinished { .. } => "STEP_FINISHED",
            Self::ReasoningStart { .. } => "REASONING_START",
            Self::ReasoningMessageStart { .. } => "REASONING_MESSAGE_START",
            Self::ReasoningMessageContent { .. } => "REASONING_MESSAGE_CONTENT",
            Self::ReasoningMessageEnd { .. } => "REASONING_MESSAGE_END",
            Self::ReasoningMessageChunk { .. } => "REASONING_MESSAGE_CHUNK",
            Self::ReasoningEnd { .. } => "REASONING_END",
            Self::ReasoningEncryptedValue { .. } => "REASONING_ENCRYPTED_VALUE",
            Self::Other(fields) => {
                let name = fields.get("type").and_then(Value::as_str);
                name.unwrap_or_default()
            }
        }
    }

    fn to_json(&self) -> JsonMap {
        if let Self::Other(fields) = self {
            return fields.clone();
        }
        match serde_json::to_value(self) {
            Ok(Value::Object(fields)) => fields,
            // An event has only texts and JSON, so writing it cannot fail.
            _ => JsonMap::new(),
        }
    }
}

fn wrong(what: &str) -> Error {
    Error::new(
        ErrorKind::InvalidValue,
        format!("This is not an event of AG-UI: {what}."),
    )
}

impl From<EventKind> for Event {
    fn from(kind: EventKind) -> Self {
        Self {
            kind,
            extra: JsonMap::new(),
        }
    }
}

impl Serialize for Event {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Event {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_json(JsonMap::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

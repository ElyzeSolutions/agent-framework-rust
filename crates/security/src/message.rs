//! A message with its label, for programs that keep their own list.

use std::fmt;

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Label, combine};

/// A message with its label.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Saved")]
#[non_exhaustive]
pub struct LabeledMessage {
    /// Who speaks.
    pub role: String,
    /// The content.
    pub content: Value,
    /// The label.
    #[serde(rename = "security_label")]
    pub label: Label,
    /// The place in the conversation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_index: Option<usize>,
    /// The labels of what the message was made of.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub source_labels: Vec<Label>,
    /// Notes.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub metadata: JsonMap,
}

/// The form in JSON. The label can be absent, but it cannot be wrong.
#[derive(Deserialize)]
struct Saved {
    role: String,
    content: Value,
    security_label: Option<Label>,
    message_index: Option<usize>,
    #[serde(default)]
    source_labels: Vec<Label>,
    #[serde(default)]
    metadata: Option<JsonMap>,
}

impl From<Saved> for LabeledMessage {
    fn from(saved: Saved) -> Self {
        let mut message = Self::from_sources(saved.role, saved.content, saved.source_labels);
        if let Some(label) = saved.security_label {
            message.label = label;
        }
        message.message_index = saved.message_index;
        message.metadata = saved.metadata.unwrap_or_default();
        message
    }
}

/// The content can be private, so it is not shown.
impl fmt::Debug for LabeledMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LabeledMessage")
            .field("role", &self.role)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

impl LabeledMessage {
    /// A message with the label of its role.
    pub fn new(role: impl Into<String>, content: impl Into<Value>) -> Self {
        Self::from_sources(role, content, Vec::new())
    }

    /// A message that was made of contents with these labels.
    ///
    /// Texts of the system and of the person are trusted. An assistant is as good as its sources. Everything else is untrusted.
    pub fn from_sources(
        role: impl Into<String>,
        content: impl Into<Value>,
        source_labels: Vec<Label>,
    ) -> Self {
        let role = role.into();
        let label = match role.as_str() {
            "assistant" if !source_labels.is_empty() => combine(&source_labels),
            "assistant" => noted(Label::default(), "assistant_no_sources"),
            "user" | "system" => noted(Label::default(), &format!("{role}_message")),
            "tool" => noted(Label::untrusted(), "tool_result"),
            _ => noted(Label::untrusted(), &format!("unknown_role_{role}")),
        };
        Self {
            role,
            content: content.into(),
            label,
            message_index: None,
            source_labels,
            metadata: JsonMap::new(),
        }
    }

    /// Reads a plain message with `role` and `content`. A message without a role is untrusted. A label in it does not count.
    #[must_use]
    pub fn from_json(message: &Value, index: Option<usize>) -> Self {
        let role = message.get("role").and_then(Value::as_str);
        let content = message.get("content").cloned();
        let content = content.unwrap_or_else(|| Value::from(""));
        let mut labeled = Self::new(role.unwrap_or("unknown"), content);
        labeled.message_index = index;
        let note = ("original_message".to_owned(), Value::Bool(true));
        labeled.metadata.extend([note]);
        labeled
    }

    /// Sets the label.
    #[must_use]
    pub fn with_label(mut self, label: Label) -> Self {
        self.label = label;
        self
    }

    /// True when the label is trusted.
    #[must_use]
    pub fn is_trusted(&self) -> bool {
        self.label.is_trusted()
    }
}

fn noted(label: Label, reason: &str) -> Label {
    let notes = [
        ("auto_labeled".to_owned(), Value::Bool(true)),
        ("reason".to_owned(), json!(reason)),
    ];
    label.with_metadata(JsonMap::from_iter(notes))
}

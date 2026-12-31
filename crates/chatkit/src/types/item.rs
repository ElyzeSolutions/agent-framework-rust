//! One item of a thread.

use std::time::SystemTime;

use agent_framework_core::types::JsonMap;
use agent_framework_transport::iso_time;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::open::open_enum;
use super::{AssistantMessageItem, StructuredInputItem, TaskItem, UserMessageItem, WorkflowItem};

/// One item of a thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ThreadItem {
    /// The id.
    pub id: String,
    /// The thread.
    pub thread_id: String,
    /// The time in ISO 8601. The browser reads a time without a zone as its own local time.
    pub created_at: String,
    /// What it is.
    #[serde(flatten)]
    pub kind: ItemKind,
}

impl ThreadItem {
    /// An item with the time of now.
    pub fn new(
        id: impl Into<String>,
        thread_id: impl Into<String>,
        kind: impl Into<ItemKind>,
    ) -> Self {
        Self {
            id: id.into(),
            thread_id: thread_id.into(),
            created_at: iso_time(SystemTime::now(), 6),
            kind: kind.into(),
        }
    }

    /// True for an item that only the program and the model can see. An unknown type with `hidden` in its name counts too.
    #[must_use]
    pub fn is_hidden(&self) -> bool {
        match &self.kind {
            ItemKind::HiddenContext(_) | ItemKind::SdkHiddenContext(_) => true,
            ItemKind::Unknown(_) => self.kind.type_name().contains("hidden"),
            _ => false,
        }
    }

    /// The item for the browser, without the values that are only for the program. A hidden item gives none.
    #[must_use]
    pub fn for_browser(mut self) -> Option<Self> {
        if let ItemKind::UserMessage(message) = &mut self.kind {
            for attachment in &mut message.attachments {
                attachment.hide();
            }
        }
        Some(self).filter(|item| !item.is_hidden())
    }
}

open_enum! {
    /// What an item is.
    ItemKind {
        /// A message of a person.
        UserMessage(UserMessageItem) = "user_message",
        /// A message of the assistant.
        AssistantMessage(AssistantMessageItem) = "assistant_message",
        /// A call of a tool in the browser.
        ClientToolCall(ClientToolCallItem) = "client_tool_call",
        /// A part of a user interface.
        Widget(WidgetItem) = "widget",
        /// An image that the assistant made.
        GeneratedImage(GeneratedImageItem) = "generated_image",
        /// Questions to the person.
        StructuredInput(StructuredInputItem) = "structured_input",
        /// One step.
        Task(TaskItem) = "task",
        /// Some steps.
        Workflow(WorkflowItem) = "workflow",
        /// The assistant waits for the person now.
        EndOfTurn(EndOfTurnItem) = "end_of_turn",
        /// A note of the program for the model.
        HiddenContext(HiddenContextItem) = "hidden_context_item",
        /// A note of the package itself for the model.
        SdkHiddenContext(SdkHiddenContextItem) = "sdk_hidden_context",
    }
}

/// A call of a tool in the browser.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ClientToolCallItem {
    /// Whether the browser answered.
    #[serde(default)]
    pub status: ClientToolCallStatus,
    /// The id of the call.
    pub call_id: String,
    /// The tool.
    pub name: String,
    /// The arguments.
    pub arguments: JsonMap,
    /// What the tool gave.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
}

/// Whether the browser answered a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ClientToolCallStatus {
    /// Not yet.
    #[default]
    Pending,
    /// Yes.
    Completed,
}

/// A part of a user interface.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WidgetItem {
    /// The component, for example a `Card`, with its children. `ChatKit` has many components, so it is plain JSON here.
    pub widget: JsonMap,
    /// The text for the clipboard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_text: Option<String>,
}

/// An image that the assistant made. While it works on it, there is no image.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GeneratedImageItem {
    /// The image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<GeneratedImage>,
}

/// An image with an address.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GeneratedImage {
    /// The id.
    pub id: String,
    /// The address. It can be a `data:` address.
    pub url: String,
}

/// The assistant waits for the person now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EndOfTurnItem {}

/// A note of the program for the model. The browser never gets it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct HiddenContextItem {
    /// A text or another JSON value.
    pub content: Value,
}

/// A note of the package itself for the model. The browser never gets it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SdkHiddenContextItem {
    /// The text.
    pub content: String,
}

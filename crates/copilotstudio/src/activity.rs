//! One item that Copilot Studio sends, and what an answer takes from it.

use agent_framework_core::types::{
    AgentResponseUpdate, Content, Error, ErrorKind, JsonMap, MergeMode, Message, Raw, Result, Role,
};
use serde_json::Value;

/// The fields of the protocol. A field with another name goes into the additional properties of the message.
const KNOWN: &[&str] = &[
    "action",
    "attachmentLayout",
    "attachments",
    "callerId",
    "channelData",
    "channelId",
    "code",
    "conversation",
    "deliveryMode",
    "entities",
    "expiration",
    "from",
    "historyDisclosed",
    "id",
    "importance",
    "inputHint",
    "label",
    "listenFor",
    "locale",
    "localTimestamp",
    "localTimezone",
    "membersAdded",
    "membersRemoved",
    "name",
    "reactionsAdded",
    "reactionsRemoved",
    "recipient",
    "relatesTo",
    "replyToId",
    "semanticAction",
    "serviceUrl",
    "speak",
    "suggestedActions",
    "summary",
    "text",
    "textFormat",
    "textHighlights",
    "timestamp",
    "topicName",
    "type",
    "value",
    "valueType",
];

/// One item of a conversation: a message, a part of a text, or an event. It is the `raw` of a message and of an update.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity(JsonMap);

impl Activity {
    /// Reads the JSON of the service.
    pub(crate) fn read(json: &[u8]) -> Result<Self> {
        // The error of the parser names a place and no text of the person.
        serde_json::from_slice(json).map(Self).map_err(|error| {
            let text = "Copilot Studio sent an activity that is not a JSON object.";
            Error::new(ErrorKind::AgentInvalidResponse, text).with_source(error)
        })
    }

    /// The whole activity.
    #[must_use]
    pub fn fields(&self) -> &JsonMap {
        &self.0
    }

    /// The type, for example `message`, `typing` or `event`.
    #[must_use]
    pub fn kind(&self) -> &str {
        self.text_of("type").unwrap_or_default()
    }

    /// The text for the person. Empty when there is none.
    #[must_use]
    pub fn text(&self) -> &str {
        self.text_of("text").unwrap_or_default()
    }

    /// The id of the activity.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        self.text_of("id")
    }

    /// The name of the author.
    #[must_use]
    pub fn author(&self) -> Option<&str> {
        self.0.get("from")?.get("name")?.as_str()
    }

    /// The id of the conversation. An empty one counts as missing.
    #[must_use]
    pub fn conversation_id(&self) -> Option<&str> {
        let id = self.0.get("conversation")?.get("id")?.as_str()?;
        Some(id).filter(|id| !id.is_empty())
    }

    fn text_of(&self, name: &str) -> Option<&str> {
        self.0.get(name).and_then(Value::as_str)
    }

    fn created_at(&self) -> Option<String> {
        self.text_of("timestamp").map(str::to_owned)
    }

    fn additional_properties(&self) -> JsonMap {
        let fields = self.0.iter();
        fields
            .filter(|(name, _)| !KNOWN.contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }

    /// A message of a whole answer, with its time.
    pub(crate) fn into_message(self) -> (Message, Option<String>) {
        let mut message = Message::new(Role::ASSISTANT, vec![Content::text(self.text())]);
        message.author_name = self.author().map(str::to_owned);
        message.message_id = self.id().map(str::to_owned);
        message.additional_properties = self.additional_properties();
        let created_at = self.created_at();
        message.raw = Raw::new(self);
        (message, created_at)
    }

    /// A part of a stream.
    pub(crate) fn into_update(self, agent_id: &str) -> AgentResponseUpdate {
        let text = Content::text(self.text()).with_merge_mode(MergeMode::Append);
        let id = self.id().map(str::to_owned);
        let mut update = AgentResponseUpdate::new(vec![text]);
        update.role = Some(Role::ASSISTANT);
        update.author_name = self.author().map(str::to_owned);
        update.response_id.clone_from(&id);
        update.message_id = id;
        update.agent_id = Some(agent_id.to_owned());
        update.created_at = self.created_at();
        update.additional_properties =
            Some(self.additional_properties()).filter(|all| !all.is_empty());
        update.raw = Raw::new(self);
        update
    }
}

//! The actions about conversations. The state holds all of them.

use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result, Role};
use uuid::Uuid;

use super::Work;
use super::fields::Fields;
use super::term::{Prose, Term};
use crate::message;
use crate::state::WorkflowState;
use crate::value::{Number, Value};

/// The most messages that one action reads, as in .NET.
const MOST: usize = 100;

/// `CreateConversation`: starts a conversation and keeps its id.
pub(super) fn create(fields: Fields<'_>) -> Result<Work> {
    let path = match fields.variable("conversationId")? {
        Some(path) => Some(path),
        None => fields.variable("path")?,
    };
    Ok(Box::new(move |call| {
        let id = Uuid::new_v4().to_string();
        call.state.add_conversation(&id)?;
        match &path {
            Some(path) => call.state.set(path, id),
            None => Ok(()),
        }
    }))
}

/// The conversation that an action is about.
struct Conversation(Option<Term>);

impl Conversation {
    fn read(fields: Fields<'_>) -> Self {
        Self(fields.term("conversationId"))
    }

    /// The id. Without a field, or with a blank one, it is the conversation of the workflow.
    fn id(&self, state: &WorkflowState) -> Result<String> {
        let given = match &self.0 {
            Some(id) => id.text(state)?,
            None => String::new(),
        };
        let id = if given.is_empty() {
            state.conversation_id().unwrap_or_default().to_owned()
        } else {
            given
        };
        Ok(id)
    }
}

/// Adds a message to a conversation. The conversation of the workflow is in two places.
fn add(state: &mut WorkflowState, id: &str, message: &Value) -> Result<()> {
    if state.conversation_id() == Some(id) {
        state.add_message(message.clone())?;
    }
    state.add_message_to(id, message.clone())
}

/// `AddConversationMessage`: adds a message with `role` and `content`, and keeps it in the variable `message`.
pub(super) fn add_message(fields: Fields<'_>) -> Result<Work> {
    let conversation = Conversation::read(fields);
    let target = fields.variable("message")?;
    let role = fields.text("role").unwrap_or("user").to_lowercase();
    // .NET documents this name for the messages of an agent.
    let role = if role == "agent" {
        "assistant".to_owned()
    } else {
        role
    };
    let metadata = fields.term("metadata");
    let mut parts = Vec::new();
    match fields.get("content") {
        Some(Value::Table(rows)) => {
            for row in rows {
                parts.push(Part::read(fields, row)?);
            }
        }
        Some(text) => parts.push(Part::read(fields, text)?),
        None => {}
    }
    Ok(Box::new(move |call| {
        let id = conversation.id(&call.state)?;
        let contents = parts.iter().map(|part| part.content(&call.state));
        let mut message = Message::new(Role::from(role.clone()), contents.collect::<Result<_>>()?)
            .with_id(Uuid::new_v4().to_string());
        if let Some(metadata) = &metadata
            && let Value::Record(metadata) = metadata.value(&call.state)?
        {
            message.additional_properties = metadata.to_json();
        }
        let message = message::to_value(&message)?;
        add(&mut call.state, &id, &message)?;
        match &target {
            Some(target) => call.state.set(target, message),
            None => Ok(()),
        }
    }))
}

/// One part of a new message.
struct Part {
    kind: Kind,
    value: Prose,
    media_type: Option<String>,
}

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Image,
    File,
}

impl Part {
    fn read(fields: Fields<'_>, value: &Value) -> Result<Self> {
        let (kind, media_type) = match value.as_record() {
            Some(part) => (part.get("type"), part.get("mediaType")),
            None => (None, None),
        };
        let kind = kind.and_then(Value::as_text).unwrap_or("Text");
        let kind = match kind.to_lowercase().as_str() {
            "text" => Kind::Text,
            "imageurl" => Kind::Image,
            "imagefile" => Kind::File,
            _ => return Err(fields.error(format!("the content type '{kind}' is not supported"))),
        };
        let text = value.get("value").unwrap_or(value);
        let value = Prose::read(text);
        let media_type = media_type.and_then(Value::as_text).map(str::to_owned);
        Ok(Self {
            kind,
            value,
            media_type,
        })
    }

    fn content(&self, state: &WorkflowState) -> Result<Content> {
        let value = self.value.text(state)?;
        Ok(match self.kind {
            Kind::Text => Content::text(value),
            Kind::Image => {
                Content::uri(value, Some(self.media_type.as_deref().unwrap_or("image/*")))?
            }
            Kind::File => Content::hosted_file(value),
        })
    }
}

/// `CopyConversationMessages`: adds messages to a conversation.
pub(super) fn copy_messages(fields: Fields<'_>) -> Work {
    let conversation = Conversation::read(fields);
    let messages = fields.term_or_blank("messages");
    Box::new(move |call| {
        let id = conversation.id(&call.state)?;
        let messages = match messages.value(&call.state)? {
            Value::Table(rows) => rows,
            Value::Blank => Vec::new(),
            one => vec![one],
        };
        for message in &messages {
            let message = message::to_value(&message::from_value(message)?)?;
            add(&mut call.state, &id, &message)?;
        }
        Ok(())
    })
}

/// `RetrieveConversationMessage`: keeps one message in the variable `message`.
pub(super) fn get_message(fields: Fields<'_>) -> Result<Work> {
    let conversation = Conversation::read(fields);
    let target = fields.target(&["message"])?;
    let wanted = fields.term_or_blank("messageId");
    Ok(Box::new(move |call| {
        let id = conversation.id(&call.state)?;
        let wanted = wanted.text(&call.state)?;
        let messages = call.state.messages(Some(&id));
        let message = messages.iter().find(|one| has_id(one, &wanted)).cloned();
        let message = message.ok_or_else(|| unknown(&wanted, &id))?;
        call.state.set(&target, message)
    }))
}

/// `RetrieveConversationMessages`: keeps messages in the variable `messages`, at most 100.
pub(super) fn get_messages(fields: Fields<'_>) -> Result<Work> {
    let conversation = Conversation::read(fields);
    let target = fields.target(&["messages"])?;
    let limit = fields.term_or_blank("limit");
    let after = fields.term("messageAfter");
    let before = fields.term("messageBefore");
    let order = fields.term_or_blank("sortOrder");
    Ok(Box::new(move |call| {
        let state = &call.state;
        let id = conversation.id(state)?;
        let limit = limit.value(state)?.as_number().and_then(Number::as_i64);
        let limit = limit.map_or(MOST, |limit| usize::try_from(limit).unwrap_or(0).min(MOST));
        let is_newest_first = order.text(state)?.eq_ignore_ascii_case("NewestFirst");
        let mut messages = state.messages(Some(&id));
        let place = |term: &Option<Term>, messages: &[Value]| -> Result<Option<usize>> {
            let Some(term) = term else { return Ok(None) };
            let wanted = term.text(state)?;
            let place = messages.iter().position(|one| has_id(one, &wanted));
            place.map(Some).ok_or_else(|| unknown(&wanted, &id))
        };
        if let Some(index) = place(&before, messages)? {
            messages = messages.get(..index).unwrap_or_default();
        }
        if let Some(index) = place(&after, messages)? {
            messages = messages.get(index + 1..).unwrap_or_default();
        }
        let found: Vec<Value> = if is_newest_first {
            messages.iter().rev().take(limit).cloned().collect()
        } else {
            messages.iter().take(limit).cloned().collect()
        };
        call.state.set(&target, Value::Table(found))
    }))
}

fn has_id(message: &Value, id: &str) -> bool {
    message.get("message_id").and_then(Value::as_text) == Some(id)
}

fn unknown(message: &str, conversation: &str) -> Error {
    let text = format!("The conversation '{conversation}' has no message '{message}'");
    Error::new(ErrorKind::InvalidValue, text)
}

//! What a workflow gives out, as contents for the screen.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, Message, ReasoningContent, Role,
};
use agent_framework_workflows::{DataType, DataValue, WorkflowData};
use serde_json::Value;

use super::requests::json_of;
use crate::protocol::Event;

/// An executor can send events of the protocol. They go to the screen as they are.
impl WorkflowData for Event {
    fn data_type() -> DataType {
        DataType::named("ag_ui_event")
    }
}

/// The parts of an output that a screen can show as text, calls and results. `None` for all other values.
///
/// Of a whole answer or a conversation only the last message of the assistant counts. An update without a role is a piece of
/// an answer, so its text counts too; an update of a tool gives only calls and results. A list counts only when each item
/// does.
///
/// A request for an approval is never a part of it. The workflow asks with a request of its own, and only that one can be
/// answered.
#[must_use]
pub fn workflow_contents(output: &DataValue) -> Option<Vec<Content>> {
    let mut contents = read(output)?;
    contents.retain(|content| content.as_approval_request().is_none());
    Some(contents).filter(|contents| !contents.is_empty())
}

fn read(output: &DataValue) -> Option<Vec<Content>> {
    match output.data_type() {
        DataType::Named(name) => match name.as_ref() {
            "string" => Some(vec![Content::text(output.get::<String>()?)]),
            "content" => Some(vec![output.get()?]),
            "message" => {
                let message: Message = output.get()?;
                (message.role == Role::ASSISTANT).then_some(message.contents)
            }
            "agent_response" => last_answer(output.get::<AgentResponse>()?.messages),
            "agent_response_update" => Some(of_update(output.get()?)),
            _ => None,
        },
        DataType::List(_) => {
            let items = items(output)?;
            let messages: Option<Vec<Message>> = items.iter().map(message).collect();
            if let Some(messages) = messages {
                return last_answer(messages);
            }
            join(&items)
        }
        DataType::Any => match json_of(output) {
            Value::String(text) => Some(vec![Content::text(text)]),
            Value::Array(items) => {
                let items: Vec<_> = items.into_iter().map(DataValue::json).collect();
                join(&items)
            }
            _ => None,
        },
        // For example a text that can be absent.
        _ => Some(vec![Content::text(output.get::<String>()?)]),
    }
}

fn join(items: &[DataValue]) -> Option<Vec<Content>> {
    let parts: Option<Vec<_>> = items.iter().map(read).collect();
    Some(parts?.into_iter().flatten().collect())
}

fn message(item: &DataValue) -> Option<Message> {
    let is_message = matches!(item.data_type(), DataType::Named(name) if name == "message");
    is_message.then(|| item.get())?
}

/// The items of a list, each with its own type.
pub(super) fn items(list: &DataValue) -> Option<Vec<DataValue>> {
    let items = list.get::<Vec<DataValue>>().or_else(|| {
        let DataType::List(item) = list.data_type() else {
            return None;
        };
        let DataType::Named(name) = item.as_ref() else {
            return None;
        };
        match name.as_ref() {
            "string" => each::<String>(list),
            "content" => each::<Content>(list),
            "message" => each::<Message>(list),
            "agent_response" => each::<AgentResponse>(list),
            "agent_response_update" => each::<AgentResponseUpdate>(list),
            "ag_ui_event" => each::<Event>(list),
            _ => None,
        }
    });
    items.filter(|items| !items.is_empty())
}

fn each<T: WorkflowData>(list: &DataValue) -> Option<Vec<DataValue>> {
    let items = list.get::<Vec<T>>()?;
    Some(items.into_iter().map(DataValue::new).collect())
}

/// The events of the protocol in an output: one, or a list with nothing else.
pub(super) fn events_in(output: &DataValue) -> Option<Vec<Event>> {
    let event = |value: &DataValue| {
        let is_event = *value.data_type() == Event::data_type();
        is_event.then(|| value.get::<Event>())?
    };
    if let Some(event) = event(output) {
        return Some(vec![event]);
    }
    if !matches!(output.data_type(), DataType::List(_)) {
        return None;
    }
    items(output)?.iter().map(event).collect()
}

/// The last message of the assistant that has contents.
fn last_answer(messages: Vec<Message>) -> Option<Vec<Content>> {
    let is_answer =
        |message: &Message| message.role == Role::ASSISTANT && !message.contents.is_empty();
    let last = messages.into_iter().rfind(is_answer)?;
    Some(last.contents)
}

fn of_update(update: AgentResponseUpdate) -> Vec<Content> {
    let mut contents = update.contents;
    match update.role {
        Some(role) if role == Role::ASSISTANT => {}
        Some(_) => contents.retain(is_of_tool),
        None => contents.retain(|content| content.as_text().is_some() || is_of_tool(content)),
    }
    contents
}

fn is_of_tool(content: &Content) -> bool {
    matches!(
        content.kind,
        ContentKind::FunctionCall(_)
            | ContentKind::FunctionResult(_)
            | ContentKind::McpCall(_)
            | ContentKind::McpResult(_)
    )
}

/// The text of the contents, without spaces at the ends.
pub(super) fn text_of(contents: &[Content]) -> Option<String> {
    let texts = contents.iter().filter_map(Content::as_text);
    let text = texts.collect::<String>().trim().to_owned();
    Some(text).filter(|text| !text.is_empty())
}

/// A text in the middle of a workflow is what the workflow thinks, not its answer. All other contents stay.
pub(super) fn as_thought(mut content: Content) -> Content {
    if let ContentKind::Text(text) = &mut content.kind {
        content.kind = ContentKind::Reasoning(ReasoningContent {
            text: Some(std::mem::take(&mut text.text)),
            ..ReasoningContent::default()
        });
    }
    content
}

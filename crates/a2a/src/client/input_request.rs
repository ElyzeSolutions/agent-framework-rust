//! The question of another agent that waits for an answer.

use a2a::Message as WireMessage;
use agent_framework_core::types::{AgentResponseUpdate, Content, JsonMap, Result};
use serde_json::Value;
use uuid::Uuid;

use crate::convert::contents_from_parts;

/// The whole message of the other agent, as JSON of the protocol.
const WHOLE_MESSAGE: &str = "a2a_input_required_message";

/// Makes one request of a question, however many parts it has.
///
/// Its id is the same each time for the same question of the same task. `occurrence` stands for the id of a question that has none.
pub(super) fn input_request(
    agent_id: &str,
    task_id: &str,
    question: Option<&WireMessage>,
    occurrence: &str,
) -> Result<Content> {
    let parts = question.map_or(&[][..], |question| &question.parts);
    let contents = contents_from_parts(parts, None)?;
    let shown = |content: &Content| {
        let text = content.as_text().map(str::to_owned);
        // Bytes inside of the message are not for a person.
        let address = content.as_media().map(|file| file.uri.clone());
        let address = address.filter(|address| !address.starts_with("data:"));
        text.or(address).filter(|text| !text.is_empty())
    };
    let texts: Vec<_> = contents.iter().filter_map(shown).collect();
    let text = if texts.is_empty() {
        "Remote A2A task requires input.".to_owned()
    } else {
        texts.join("\n")
    };
    let own_id = question.map(|question| question.message_id.as_str());
    let own_id = own_id.filter(|id| !id.is_empty());
    let id = request_id(agent_id, task_id, own_id.unwrap_or(occurrence));
    let mut properties = JsonMap::new();
    if let Some(question) = question {
        let message = serde_json::to_value(question)?;
        properties.insert(WHOLE_MESSAGE.to_owned(), message);
    }
    // A text has no field for an id. In JSON it can have one, and this is the form of the Python version.
    let mut fields = JsonMap::new();
    fields.insert("type".to_owned(), "text".into());
    fields.insert("id".to_owned(), id.into());
    fields.insert("text".to_owned(), text.into());
    fields.insert("user_input_request".to_owned(), true.into());
    fields.insert("additional_properties".to_owned(), properties.into());
    Content::from_json(fields)
}

/// The id of a question of another agent. An answer names it.
#[must_use]
pub fn input_request_id(request: &Content) -> Option<String> {
    let id = request.to_json().remove("id")?;
    if let Value::String(id) = id {
        Some(id)
    } else {
        None
    }
}

/// The ids of all questions in an update.
pub(super) fn request_ids(update: &AgentResponseUpdate) -> Vec<String> {
    let requests = update.user_input_requests();
    requests.filter_map(input_request_id).collect()
}

/// The lengths keep two different pairs of ids apart.
fn request_id(agent_id: &str, task_id: &str, occurrence: &str) -> String {
    let (agent, task) = (agent_id.chars().count(), task_id.chars().count());
    let name = format!("{agent}:{agent_id}{task}:{task_id}{occurrence}");
    let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes());
    format!("a2a-input-{id}")
}

//! What a knowledge base answered, as messages with citations.

use std::sync::Arc;

use agent_framework_types::{Annotation, Content, JsonMap, Message, Raw, Result, Role};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::connection::invalid;

const NOTHING: &str = "No results found from Knowledge Base.";
/// The names of the address in the kinds of references.
const URLS: [&str; 4] = ["url", "blobUrl", "docUrl", "webUrl"];

#[derive(Deserialize)]
struct Answer {
    response: Option<Vec<Part>>,
    references: Option<Vec<JsonMap>>,
}

#[derive(Deserialize)]
struct Part {
    role: Option<String>,
    content: Option<Vec<Item>>,
}

/// A text or a picture. Another kind of item has neither.
#[derive(Deserialize)]
struct Item {
    text: Option<String>,
    image: Option<Image>,
}

#[derive(Deserialize)]
struct Image {
    url: Option<String>,
}

impl Item {
    fn content(self) -> Option<Content> {
        if let Some(text) = self.text {
            return (!text.is_empty()).then(|| Content::text(text));
        }
        // An address that is none is no picture.
        Content::uri(self.image?.url?, Some("image/png")).ok()
    }
}

/// The messages of the answer. An answer without one gives a message that says so.
pub(super) fn messages(answer: Value) -> Result<Vec<Message>> {
    let answer: Answer = serde_json::from_value(answer)
        .map_err(|error| invalid("is not one of a knowledge base").with_source(error))?;
    let references = answer.references.unwrap_or_default();
    let citations: Vec<_> = references.iter().map(citation).collect();
    let references = Arc::new(references);
    let message = |part: Part| {
        let mut contents: Vec<_> = part
            .content?
            .into_iter()
            .filter_map(Item::content)
            .collect();
        if contents.is_empty() {
            return None;
        }
        if !citations.is_empty() {
            for content in &mut contents {
                content.annotations = Some(citations.clone());
                content.raw = Raw::shared(Arc::clone(&references) as _);
            }
        }
        // The service must not speak with the voice of the program.
        let role = match part.role.as_deref() {
            Some("user") => Role::USER,
            _ => Role::ASSISTANT,
        };
        Some(Message::new(role, contents))
    };
    let mut found: Vec<_> = answer
        .response
        .into_iter()
        .flatten()
        .filter_map(message)
        .collect();
    if found.is_empty() {
        found.push(Message::assistant(NOTHING));
    }
    Ok(found)
}

/// True for a value that says nothing.
fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

/// A citation with all that the reference says.
fn citation(reference: &JsonMap) -> Annotation {
    let mut rest = reference.clone();
    let mut take = |name: &str| rest.remove(name).filter(|value| !is_empty(value));
    let url = URLS.into_iter().find_map(&mut take);
    let id = take("id").unwrap_or_default();
    let title = take("title").unwrap_or_else(|| id.clone());
    let mut more = JsonMap::from_iter([
        ("reference_id".to_owned(), id),
        (
            "reference_type".to_owned(),
            take("type").unwrap_or_default(),
        ),
        (
            "activity_source".to_owned(),
            take("activitySource").unwrap_or_default(),
        ),
    ]);
    let names = [
        ("reranker_score", "rerankerScore"),
        ("source_data", "sourceData"),
        ("doc_key", "docKey"),
    ];
    for (name, theirs) in names {
        if let Some(value) = take(theirs) {
            more.insert(name.to_owned(), value);
        }
    }
    if let Some(label) = take("searchSensitivityLabelInfo") {
        let read = |name: &str| label.get(name).cloned().unwrap_or_default();
        let label = json!({
            "display_name": read("displayName"),
            "sensitivity_label_id": read("sensitivityLabelId"),
            "is_encrypted": read("isEncrypted"),
        });
        more.insert("sensitivity_label".to_owned(), label);
    }
    rest.retain(|_, value| !is_empty(value));
    if !rest.is_empty() {
        more.insert("service_properties".to_owned(), Value::Object(rest));
    }
    Annotation::citation()
        .with("url", url.unwrap_or_else(|| json!("")))
        .with("title", title)
        .with("additional_properties", more)
}

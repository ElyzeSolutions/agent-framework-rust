//! Writes the state and the questions.

use agent_framework_core::decision::{
    DecisionForm, DecisionItem, DecisionQuestion, DecisionRequest,
};
use agent_framework_core::types::{Content, ContentKind, Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

use crate::request::item::{Item, fact};

/// The body of a request, without the model and without options.
pub(super) fn body(request: &DecisionRequest) -> Result<JsonMap> {
    let state = request.state.iter().map(|state| Ok(state_part(state)));
    let contents = request.contents.iter().map(part);
    let parts = state.chain(contents).collect::<Result<Vec<_>>>()?;
    let message = Item::new("message").with("role", "user");
    let message = Value::from(message.with("content", parts));
    let questions = request.questions().iter().map(question);
    let questions = questions.collect::<Result<Vec<_>>>()?;
    Ok(JsonMap::from_iter([
        ("input".to_owned(), vec![message].into()),
        ("questions".to_owned(), questions.into()),
    ]))
}

/// The service takes only an object as JSON.
fn state_part(state: &Value) -> Value {
    match state {
        Value::Object(_) => {
            let data = vec![state.clone()];
            Item::new("input_json").with("data", data).into()
        }
        Value::String(text) => text_part(text),
        other => text_part(&other.to_string()),
    }
}

fn text_part(text: &str) -> Value {
    Item::new("input_text").with("text", text).into()
}

fn part(content: &Content) -> Result<Value> {
    if let Some(text) = content.as_text() {
        return Ok(text_part(text));
    }
    let (ContentKind::Data(media) | ContentKind::Uri(media)) = &content.kind else {
        return Err(unsupported(content, "in a decision"));
    };
    if !content.has_top_level_media_type("image").unwrap_or(false) {
        return Err(unsupported(content, "in a decision"));
    }
    let detail = fact(&content.additional_properties, "image_detail", "detail");
    let image = Item::new("input_image").with("image_url", media.uri.as_str());
    Ok(image.maybe("detail", detail.and_then(Value::as_str)).into())
}

fn unsupported(content: &Content, place: &str) -> Error {
    let kind = content.type_name();
    let text = match content.media_type() {
        Some(media_type) => format!("The API takes no '{kind}' of type '{media_type}' {place}."),
        None => format!("The API takes no '{kind}' {place}."),
    };
    Error::new(ErrorKind::Unsupported, text)
}

fn question(question: &DecisionQuestion) -> Result<Value> {
    let instructions = question.instructions.iter().map(part);
    let mut instructions = instructions.collect::<Result<Vec<_>>>()?;
    let item = match &question.form {
        DecisionForm::Binary {
            true_description,
            false_description,
        } => {
            // The API has no place for what the two answers mean.
            let outcomes = [
                ("If true: ", true_description),
                ("If false: ", false_description),
            ];
            for (label, description) in outcomes {
                let description = description.as_deref().unwrap_or_default();
                if !description.is_empty() {
                    instructions.push(text_part(label));
                    for content in description {
                        instructions.push(part(content)?);
                    }
                }
            }
            Item::new("predicate")
        }
        DecisionForm::Choice { candidates } => {
            Item::new("choice").with("choices", items("value", candidates)?)
        }
        DecisionForm::Score { levels } => {
            Item::new("score").with("levels", items("label", levels)?)
        }
        _ => {
            let text = format!("The API has no question as '{}'.", question.id);
            return Err(Error::new(ErrorKind::Unsupported, text));
        }
    };
    if instructions.is_empty() {
        // The service refuses a question without instructions.
        instructions.push(text_part(""));
    }
    let item = item.with("instructions", instructions);
    Ok(item.with("name", question.id.as_str()).into())
}

/// The candidates or the levels. `key` is the name of the field with the id.
fn items(key: &str, items: &[DecisionItem]) -> Result<Vec<Value>> {
    let write = |item: &DecisionItem| {
        let mut text = String::new();
        for content in &item.description {
            let part = content.as_text().ok_or_else(|| {
                unsupported(content, "in the description of a candidate or of a level")
            })?;
            text.push_str(part);
        }
        let fields = [
            (key.to_owned(), Value::from(item.id.as_str())),
            ("description".to_owned(), text.into()),
        ];
        Ok(Value::Object(JsonMap::from_iter(fields)))
    };
    items.iter().map(write).collect()
}

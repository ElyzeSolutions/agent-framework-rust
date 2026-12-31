//! Items of a model that uses a computer.

use agent_framework_core::types::{ComputerCall, ComputerResult, Content, JsonMap, SafetyCheck};
use serde_json::{Value, json};

use super::{filled, needed, needed_object, text};
use crate::failure::{Failure, Result};

/// Checks without an id cannot be confirmed, so they are an error.
fn checks(item: &JsonMap, key: &str) -> Result<Option<Vec<SafetyCheck>>> {
    let Some(list) = item.get(key).filter(|list| !list.is_null()) else {
        return Ok(None);
    };
    let wrong = |text: &'static str| Failure::broken(text);
    let list = list.as_array();
    let list = list.ok_or_else(|| wrong("Computer safety checks must be a list."))?;
    let one = |check: &Value| {
        let field = |key: &str| check.get(key).filter(|value| !value.is_null());
        let id = field("id").and_then(Value::as_str);
        let id = id.filter(|id| !id.is_empty());
        let id = id.ok_or_else(|| wrong("Computer safety checks require an id."))?;
        let words = |key: &'static str| match field(key) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => {
                let text = format!("Computer safety check {key} must be a string.");
                Err(Failure::broken(text))
            }
        };
        Ok(SafetyCheck {
            id: id.to_owned(),
            code: words("code")?,
            message: words("message")?,
            ..SafetyCheck::default()
        })
    };
    list.iter().map(one).collect::<Result<_>>().map(Some)
}

pub(super) fn call(item: &JsonMap) -> Result<Content> {
    let one = item.get("action").filter(|action| !action.is_null());
    let many = item.get("actions").and_then(Value::as_array);
    let many = many.filter(|actions| !actions.is_empty());
    let actions = match (many, one) {
        (Some(actions), _) => actions.clone(),
        (None, Some(action)) => vec![action.clone()],
        (None, None) => {
            let text = "Computer call is missing its ordered actions.";
            return Err(Failure::broken(text));
        }
    };
    let content: Content = ComputerCall {
        id: needed(item, "id")?.to_owned(),
        call_id: needed(item, "call_id")?.to_owned(),
        actions,
        status: text(item, "status").map(str::to_owned),
        pending_safety_checks: checks(item, "pending_safety_checks")?,
        ..ComputerCall::default()
    }
    .into();
    if many.is_some() {
        return Ok(content);
    }
    // The provider must get the call back in the same form.
    Ok(content
        .with_property("openai", json!({"computer_action_format": "single"}))
        .with_property("computer_action_format", "single"))
}

pub(crate) fn result(item: &JsonMap) -> Result<Content> {
    Ok(ComputerResult {
        id: text(item, "id").map(str::to_owned),
        call_id: needed(item, "call_id")?.to_owned(),
        screenshot: Some(Box::new(screenshot(needed_object(item, "output")?)?)),
        status: text(item, "status").map(str::to_owned),
        acknowledged_safety_checks: checks(item, "acknowledged_safety_checks")?,
    }
    .into())
}

/// The picture of a screen: its address or the id of a file.
pub(super) fn screenshot(output: &JsonMap) -> Result<Content> {
    if text(output, "type") != Some("computer_screenshot") {
        let text = "Computer call output must contain a computer screenshot.";
        return Err(Failure::broken(text));
    }
    let id = filled(output, "file_id");
    let content = match (filled(output, "image_url"), id) {
        (Some(url), None) => Content::uri(url, None)?,
        (Some(url), Some(id)) => {
            let mut content = Content::uri(url, None)?.with_property("file_id", id);
            if let Some(media) = content.as_media_mut() {
                media.file_id = Some(id.to_owned());
            }
            content
        }
        (None, Some(id)) => Content::hosted_file(id),
        (None, None) => {
            let text = "Computer screenshot is missing its image URL or file ID.";
            return Err(Failure::broken(text));
        }
    };
    Ok(match filled(output, "detail") {
        Some(detail) => content
            .with_property("openai", json!({"image_detail": detail}))
            .with_property("detail", detail),
        None => content.with_property("openai", json!({})),
    })
}

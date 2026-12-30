//! Actions on a computer and the screenshots after them.

use agent_framework_core::types::{
    ComputerCall, ComputerResult, Content, ContentKind, Error, ErrorKind, Result, SafetyCheck,
};
use serde_json::Value;

use super::item::{Item, fact, is_set, not_empty};

/// The item for a call.
pub(super) fn call(content: &Content, call: &ComputerCall) -> Result<Value> {
    if call.id.is_empty() || call.call_id.is_empty() || call.actions.is_empty() {
        return Err(wrong("Computer calls require an id, call_id, and actions."));
    }
    let item = Item::new("computer_call")
        .with("id", call.id.as_str())
        .with("call_id", call.call_id.as_str())
        .maybe("status", call.status.as_deref())
        .maybe(
            "pending_safety_checks",
            call.pending_safety_checks.as_deref().map(checks),
        );
    let key = "computer_action_format";
    let format = fact(&content.additional_properties, key, key);
    if format.and_then(Value::as_str) != Some("single") {
        return Ok(item.with("actions", call.actions.clone()).into());
    }
    let [action] = call.actions.as_slice() else {
        return Err(wrong("A preview computer call must contain one action."));
    };
    Ok(item.with("action", action.clone()).into())
}

/// The item for a result.
pub(super) fn result(result: &ComputerResult) -> Result<Value> {
    let (Some(screenshot), false) = (&result.screenshot, result.call_id.is_empty()) else {
        return Err(wrong("Computer results require a call_id and screenshot."));
    };
    let item = Item::new("computer_call_output")
        .with("call_id", result.call_id.as_str())
        .with("output", image(screenshot)?)
        .maybe("id", result.id.as_deref())
        .maybe("status", result.status.as_deref())
        .maybe(
            "acknowledged_safety_checks",
            result.acknowledged_safety_checks.as_deref().map(checks),
        );
    Ok(item.into())
}

fn image(screenshot: &Content) -> Result<Value> {
    let properties = &screenshot.additional_properties;
    let property = |key: &str| properties.get(key).filter(|value| is_set(value)).cloned();
    let item = Item::new("computer_screenshot");
    let item = match &screenshot.kind {
        ContentKind::Data(media) | ContentKind::Uri(media) if !media.uri.is_empty() => {
            let id = not_empty(media.file_id.as_deref()).map(Value::from);
            item.with("image_url", media.uri.as_str())
                .maybe("file_id", id.or_else(|| property("file_id")))
        }
        ContentKind::HostedFile(file) if !file.file_id.is_empty() => item
            .with("file_id", file.file_id.as_str())
            .maybe("image_url", property("image_url")),
        _ => {
            return Err(wrong(
                "A computer screenshot must have an image URL or file ID.",
            ));
        }
    };
    let detail = fact(properties, "image_detail", "detail").filter(|detail| is_set(detail));
    Ok(item.maybe("detail", detail.cloned()).into())
}

fn checks(checks: &[SafetyCheck]) -> Vec<Value> {
    let check = |check: &SafetyCheck| {
        let mut out = agent_framework_core::types::JsonMap::new();
        out.insert("id".to_owned(), check.id.as_str().into());
        for (key, value) in [("code", &check.code), ("message", &check.message)] {
            if let Some(value) = value {
                out.insert(key.to_owned(), value.as_str().into());
            }
        }
        Value::Object(out)
    };
    checks.iter().map(check).collect()
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}

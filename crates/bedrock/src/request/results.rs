//! What a tool gave becomes blocks of the service.

use std::borrow::Cow;

use agent_framework_core::types::{Content, FunctionResult};
use serde_json::{Value, json};

use crate::object;

/// The blocks of a result.
///
/// Only a JSON object can be a `json` block: the service refuses numbers, booleans and lists in it.
pub(super) fn blocks(result: &FunctionResult) -> Vec<Value> {
    if let (None, Some(value)) = (items(result), &result.result)
        && !value.is_string()
    {
        return of_value(value.clone());
    }
    let text = text(result);
    match serde_json::from_str(&text) {
        Ok(value @ (Value::Object(_) | Value::Array(_) | Value::String(_))) => of_value(value),
        // A number stays as the tool wrote it, with all its digits.
        _ => vec![json!({"text": text})],
    }
}

/// The result as one text.
pub(super) fn text(result: &FunctionResult) -> Cow<'_, str> {
    let Some(items) = items(result) else {
        return match &result.result {
            None | Some(Value::Null) => "".into(),
            Some(Value::String(text)) => text.into(),
            Some(value) => value.to_string().into(),
        };
    };
    if items.iter().any(|item| item.as_media().is_some()) {
        tracing::warn!(
            "Bedrock does not support rich content (images, audio) in tool results. Rich content items will be omitted."
        );
    }
    let texts: Vec<_> = items.iter().filter_map(Content::as_text).collect();
    match texts.as_slice() {
        [text] => (*text).into(),
        texts => texts.join("\n").into(),
    }
}

fn items(result: &FunctionResult) -> Option<&[Content]> {
    result.items.as_deref().filter(|items| !items.is_empty())
}

/// The values of a list become one block each, at every depth.
fn of_value(value: Value) -> Vec<Value> {
    match value {
        Value::Array(values) => {
            let blocks: Vec<_> = values.into_iter().flat_map(of_value).collect();
            if blocks.is_empty() {
                vec![json!({"text": ""})]
            } else {
                blocks
            }
        }
        Value::Object(_) => vec![object([("json", value)])],
        Value::String(text) => vec![json!({"text": text})],
        other => vec![json!({"text": other.to_string()})],
    }
}

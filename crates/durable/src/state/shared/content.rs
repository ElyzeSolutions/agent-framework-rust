//! One part of a message.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use super::super::json::object;
use super::{Names, has_profile, pack, unpack, usage_to_core, usage_to_shared};
use crate::invalid;

const ENCODING: &str = "pythonContentEncoding";
const ENCODING_PROFILE: &str = "agent-framework-python.content";

/// The kind in the framework, the shared kind, and the names of its fields.
const KINDS: [(&str, &str, &Names); 10] = [
    (
        "data",
        "data",
        &[("uri", "uri"), ("media_type", "mediaType")],
    ),
    (
        "error",
        "error",
        &[
            ("message", "message"),
            ("error_code", "errorCode"),
            ("error_details", "details"),
        ],
    ),
    (
        "function_call",
        "functionCall",
        &[
            ("call_id", "callId"),
            ("name", "name"),
            ("arguments", "arguments"),
        ],
    ),
    (
        "function_result",
        "functionResult",
        &[("call_id", "callId"), ("result", "result")],
    ),
    ("hosted_file", "hostedFile", &[("file_id", "fileId")]),
    (
        "hosted_vector_store",
        "hostedVectorStore",
        &[("vector_store_id", "vectorStoreId")],
    ),
    ("usage", "usage", &[("usage_details", "usage")]),
    ("text", "text", &[("text", "text")]),
    ("text_reasoning", "reasoning", &[("text", "text")]),
    ("uri", "uri", &[("uri", "uri"), ("media_type", "mediaType")]),
];

/// The shared form of a content in the JSON of the framework.
pub(crate) fn content_to_shared(content: Value) -> Result<Value> {
    let Value::Object(mut source) = content else {
        return Err(invalid("Expected a JSON object in a terminal response."));
    };
    let kind = source
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if kind.is_empty() {
        return Err(invalid("Core content requires a non-empty type."));
    }
    let Some((_, shared, names)) = KINDS.iter().find(|(core, ..)| *core == kind) else {
        let encoding = json!({"profile": ENCODING_PROFILE, "version": 1});
        return Ok(json!({"$type": "unknown", "content": source, ENCODING: encoding}));
    };
    let properties = source.remove("additional_properties");
    let mut target = pack(source, names);
    target.insert("$type".to_owned(), (*shared).into());
    if let Some(properties) = properties {
        object(&properties, "additional_properties")?;
        target.insert("extensionData".to_owned(), properties);
    }
    if let Some(usage) = target.get_mut("usage") {
        *usage = usage_to_shared(usage)?;
    }
    Ok(target.into())
}

/// Who wrote a content.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    /// The saved answer of a turn.
    Answer,
    /// An entry of the conversation. The Python version keeps the properties of a content in the profile there.
    Entry,
}

/// The JSON of the framework for a shared content that passed the check.
pub(crate) fn content_to_core(content: &Value, owner: Owner) -> Result<Value> {
    let source = object(content, "content")?;
    let kind = source
        .get("$type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if kind == "unknown" {
        let inner = source.get("content").unwrap_or(&Value::Null);
        if has_profile(source.get(ENCODING), ENCODING_PROFILE) {
            return Ok(object(inner, "The Python content profile")?.clone().into());
        }
        // It can look like a call of a tool. Nobody must run it, so it stays closed.
        return Ok(json!({"type": "unknown", "additional_properties": {"content": inner}}));
    }
    let (core, _, names) = (KINDS.iter().find(|(_, shared, _)| *shared == kind))
        .ok_or_else(|| invalid("Unsupported shared content discriminator."))?;
    let mut target: JsonMap = unpack(source, names)?;
    let own = target.get("additional_properties");
    let has_own = own.is_some_and(Value::is_object);
    if own.is_some() && (owner == Owner::Answer || !has_own) {
        return Err(invalid("Core field metadata cannot override known fields."));
    }
    // This field is open in the shared form, so it can be another value than an object.
    if let Some(data @ Value::Object(_)) = source.get("extensionData")
        && !has_own
    {
        target.insert("additional_properties".to_owned(), data.clone());
    }
    target.insert("type".to_owned(), (*core).into());
    if *core == "error" {
        details_to_text(&mut target);
    }
    if let Some(usage) = source.get("usage").filter(|_| *core == "usage") {
        target.insert("usage_details".to_owned(), usage_to_core(usage)?);
    }
    Ok(target.into())
}

/// The details of an error can be any JSON in the saved form, and a text in the framework.
fn details_to_text(error: &mut JsonMap) {
    if let Some(details) = error.get_mut("error_details")
        && !matches!(details, Value::Null | Value::String(_))
    {
        *details = details.to_string().into();
    }
}

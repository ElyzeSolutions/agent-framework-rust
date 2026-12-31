//! Messages, their contents and whole answers.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::Value;

use super::super::StoredMessage;
use super::super::json::{array, object, one_of, optional_object, required, texts};
use super::{Instant, check_counter, check_identifier};
use crate::invalid;

const ROLES: [&str; 5] = ["user", "assistant", "system", "tool", "developer"];

/// The most characters of the token of a provider.
const MAX_TOKEN: usize = 16_384;

pub(crate) fn check_usage(value: &Value) -> Result<()> {
    let usage = object(value, "usage")?;
    for field in ["inputTokenCount", "outputTokenCount", "totalTokenCount"] {
        if let Some(count) = usage.get(field) {
            check_counter(count, &format!("usage.{field}"), 0)?;
        }
    }
    optional_object(usage, "extensionData", "usage")
}

/// The fields that a content needs, and the ones that are texts. Each other field is open.
fn fields(kind: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match kind {
        "data" | "uri" => (&["uri"], &["uri", "mediaType"]),
        "error" => (&[], &["message", "errorCode"]),
        "functionCall" => (&["callId", "name"], &["callId", "name"]),
        "functionResult" => (&["callId"], &["callId"]),
        "hostedFile" => (&["fileId"], &["fileId"]),
        "hostedVectorStore" => (&["vectorStoreId"], &["vectorStoreId"]),
        "usage" => (&["usage"], &[]),
        "text" => (&["text"], &["text"]),
        "reasoning" => (&[], &["text"]),
        "unknown" => (&["content"], &[]),
        _ => return None,
    })
}

fn check_content(value: &Value) -> Result<()> {
    let content = object(value, "content")?;
    let kind = content.get("$type").and_then(Value::as_str);
    let (needed, text) = (kind.and_then(fields))
        .ok_or_else(|| invalid("Content $type is missing or unsupported."))?;
    for field in needed {
        required(content, field, "content")?;
    }
    texts(content, text, "content")?;
    match (kind, content.get("arguments"), content.get("usage")) {
        (Some("functionCall"), Some(arguments), _)
            if !(arguments.is_object() || arguments.is_string()) =>
        {
            Err(invalid(
                "Function arguments must be an object or an original string.",
            ))
        }
        (Some("usage"), _, Some(usage)) => check_usage(usage),
        _ => Ok(()),
    }
}

pub(super) fn check_messages(value: &Value, is_current: bool) -> Result<()> {
    for item in array(value, "messages")? {
        let message = object(item, "message")?;
        if is_current {
            one_of(message.get("role"), &ROLES, "message.role")?;
        } else {
            required(message, "role", "message")?;
            texts(message, &["role"], "message")?;
        }
        texts(message, &["authorName", "messageId"], "message")?;
        if let Some(at) = message.get("createdAt") {
            Instant::read(at, "message.createdAt")?;
        }
        optional_object(message, "extensionData", "message")?;
        StoredMessage::new(message).check_history_id()?;
        if let Some(contents) = message.get("contents") {
            for content in array(contents, "message.contents")? {
                check_content(content)?;
            }
        }
    }
    Ok(())
}

/// Checks a whole answer. The token of a provider is not decoded: only its reader knows what is in it.
pub(crate) fn check_response(response: &JsonMap) -> Result<()> {
    let messages = required(response, "messages", "terminal response")?;
    check_messages(messages, true)?;
    for field in ["responseId", "agentId", "finishReason"] {
        if let Some(id) = response.get(field) {
            check_identifier(id, &format!("response.{field}"))?;
        }
    }
    if let Some(at) = response.get("createdAt") {
        Instant::read(at, "response.createdAt")?;
    }
    if let Some(usage) = response.get("usage") {
        check_usage(usage)?;
    }
    if let Some(data) = response.get("extensionData") {
        for key in object(data, "response.extensionData")?.keys() {
            check_identifier(&Value::from(key.as_str()), "response.extensionData key")?;
        }
    }
    let token = response.get("continuationToken");
    if token.is_some_and(|token| !token.as_str().is_some_and(is_base64)) {
        return Err(invalid(
            "response.continuationToken must be base64 with at most 16384 characters.",
        ));
    }
    Ok(())
}

/// Base64 with its `=` signs at the end.
fn is_base64(text: &str) -> bool {
    let body = text.trim_end_matches('=');
    text.len() <= MAX_TOKEN
        && text.len().is_multiple_of(4)
        && text.len() - body.len() <= 2
        && (body.bytes()).all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
}

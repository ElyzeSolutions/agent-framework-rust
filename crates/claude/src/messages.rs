//! What the messages of Claude Code mean for an answer.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorKind, FinishReason, JsonMap,
    MergeMode, Raw, Result, Role, UsageDetails,
};
use serde_json::Value;

/// The name of the property of an answer that holds the value for `ClaudeOptions::output_schema`.
pub const STRUCTURED_OUTPUT: &str = "structured_output";

/// The value that Claude made for [`ClaudeOptions::output_schema`](crate::ClaudeOptions::output_schema).
#[must_use]
pub fn structured_output(answer: &AgentResponse) -> Option<&Value> {
    answer.additional_properties.get(STRUCTURED_OUTPUT)
}

/// One message.
pub(crate) enum News {
    /// It says nothing about the answer.
    Nothing,
    /// A part of the answer.
    Part(Box<AgentResponseUpdate>),
    /// The answer is complete.
    End(Box<JsonMap>),
}

/// Reads a message.
///
/// # Errors
///
/// The message is an error of Claude.
pub(crate) fn read(message: JsonMap) -> Result<News> {
    match text(&message, "type") {
        "stream_event" => {
            Ok(part(message).map_or(News::Nothing, |part| News::Part(Box::new(part))))
        }
        // Its texts came already as parts.
        "assistant" => service_error(&message).map_or(Ok(News::Nothing), Err),
        "result" => Ok(News::End(Box::new(message))),
        _ => Ok(News::Nothing),
    }
}

fn text<'a>(map: &'a JsonMap, name: &str) -> &'a str {
    map.get(name).and_then(Value::as_str).unwrap_or_default()
}

fn part(message: JsonMap) -> Option<AgentResponseUpdate> {
    let event = message.get("event")?.as_object()?;
    if text(event, "type") != "content_block_delta" {
        return None;
    }
    let delta = event.get("delta")?.as_object()?;
    let mut content = match text(delta, "type") {
        "text_delta" => Some(text(delta, "text"))
            .filter(|text| !text.is_empty())
            .map(Content::text),
        "thinking_delta" => {
            let thinking = Some(text(delta, "thinking")).filter(|text| !text.is_empty());
            thinking.map(Content::reasoning)
        }
        _ => None,
    }?
    .with_merge_mode(MergeMode::Append);
    let raw = Raw::shared(Arc::new(Value::from(message)));
    content.raw = raw.clone();
    Some(AgentResponseUpdate {
        role: Some(Role::ASSISTANT),
        raw,
        ..AgentResponseUpdate::new(vec![content])
    })
}

fn service_error(message: &JsonMap) -> Option<Error> {
    let error = Some(text(message, "error")).filter(|error| !error.is_empty())?;
    let known = match error {
        "authentication_failed" => "Authentication failed with Claude API",
        "billing_error" => "Billing error with Claude API",
        "rate_limit" => "Rate limit exceeded for Claude API",
        "invalid_request" => "Invalid request to Claude API",
        "server_error" => "Claude API server error",
        "unknown" => "Unknown error from Claude API",
        other => &format!("Claude API error: {other}"),
    };
    let blocks = message
        .get("message")
        .and_then(|message| message.get("content"));
    let mut blocks = blocks.and_then(Value::as_array).into_iter().flatten();
    let detail = blocks.find_map(|block| {
        let block = block.as_object()?;
        (text(block, "type") == "text").then(|| text(block, "text"))
    });
    let kind = if error == "authentication_failed" {
        ErrorKind::AgentInvalidAuth
    } else {
        ErrorKind::Agent
    };
    Some(Error::new(
        kind,
        detail.map_or_else(|| known.to_owned(), |detail| format!("{known}: {detail}")),
    ))
}

/// The error of a result.
pub(crate) fn result_error(result: &JsonMap) -> Option<Error> {
    if result.get("is_error") != Some(&Value::Bool(true)) {
        return None;
    }
    let errors = result
        .get("errors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let errors: Vec<_> = errors.filter_map(Value::as_str).collect();
    let text = match text(result, "result") {
        "" if errors.is_empty() => "Unknown error from Claude API".to_owned(),
        "" => errors.join("; "),
        text => text.to_owned(),
    };
    Some(Error::new(
        ErrorKind::Agent,
        format!("Claude API error: {text}"),
    ))
}

/// The last part of an answer: the counts and the reason of the end.
pub(crate) fn end(result: &JsonMap) -> Option<AgentResponseUpdate> {
    let usage = usage(result);
    let finish_reason = finish_reason(text(result, "stop_reason"));
    if usage.is_none() && finish_reason.is_none() {
        return None;
    }
    let raw = Raw::shared(Arc::new(Value::from(result.clone())));
    let contents = usage.map(|usage| {
        let mut content = Content::usage(usage).with_merge_mode(MergeMode::Replace);
        content.raw = raw.clone();
        content
    });
    Some(AgentResponseUpdate {
        finish_reason,
        raw,
        ..AgentResponseUpdate::new(contents.into_iter().collect())
    })
}

fn usage(result: &JsonMap) -> Option<UsageDetails> {
    let usage = result.get("usage")?.as_object()?;
    let count = |name: &str| usage.get(name).and_then(Value::as_i64);
    let (input, output) = (count("input_tokens"), count("output_tokens"));
    let created = count("cache_creation_input_tokens");
    let read = count("cache_read_input_tokens");
    // The service counts the tokens of the cache apart.
    let input = [input, created, read]
        .into_iter()
        .flatten()
        .reduce(i64::saturating_add);
    let total = input
        .zip(output)
        .map(|(input, output)| input.saturating_add(output));
    let mut details = UsageDetails::new();
    for (name, count) in [
        (UsageDetails::INPUT, input),
        (UsageDetails::OUTPUT, output),
        (UsageDetails::TOTAL, total),
        (UsageDetails::CACHE_CREATION, created),
        (UsageDetails::CACHE_READ, read),
    ] {
        if count.is_some() {
            details.set(name, count);
        }
    }
    (!details.is_empty()).then_some(details)
}

fn finish_reason(reason: &str) -> Option<FinishReason> {
    Some(match reason {
        "" => return None,
        "end_turn" | "stop_sequence" => FinishReason::STOP,
        "max_tokens" => FinishReason::LENGTH,
        // The call waits for a person.
        "tool_use" | "tool_deferred" => FinishReason::TOOL_CALLS,
        "refusal" => FinishReason::CONTENT_FILTER,
        other => other.to_owned().into(),
    })
}

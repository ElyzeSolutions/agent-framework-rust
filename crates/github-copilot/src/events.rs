//! What the events of GitHub Copilot mean for an answer.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponseUpdate, Content, ContentKind, Error, ErrorKind, JsonMap, MergeMode, Raw, Result,
    Role, UsageDetails,
};
use copilot_sdk::SessionEvent;
use serde_json::Value;

const ABORTED: &str = "GitHub Copilot session aborted before response completed";
/// Counts of GitHub Copilot that have no name in the framework.
const MORE_COUNTS: [&str; 2] = ["cost", "duration"];

/// What an event says.
pub(crate) enum News {
    /// Nothing about the answer.
    Nothing,
    /// A part of the answer.
    Part(Box<AgentResponseUpdate>),
    /// A whole message.
    Message(Box<Whole>),
    /// The answer is complete.
    End,
}

/// A message of the model.
pub(crate) struct Whole {
    pub(crate) id: Option<String>,
    pub(crate) text: String,
    pub(crate) created_at: String,
    pub(crate) raw: Raw,
    /// A part of GitHub Copilot that works for the main one wrote it.
    pub(crate) is_inner: bool,
}

impl Whole {
    /// The message as one part.
    pub(crate) fn part(self) -> AgentResponseUpdate {
        let content = (!self.text.is_empty()).then(|| {
            let mut content = Content::text(self.text);
            content.raw = self.raw.clone();
            content
        });
        AgentResponseUpdate {
            role: Some(Role::ASSISTANT),
            response_id: self.id.clone(),
            message_id: self.id,
            created_at: Some(self.created_at),
            raw: self.raw,
            ..AgentResponseUpdate::new(content.into_iter().collect())
        }
    }
}

/// Reads an event. `request` is the id of the message that this run sent.
///
/// # Errors
///
/// The event says that the run failed.
pub(crate) fn read(event: &SessionEvent, request: Option<&str>) -> Result<News> {
    let data = &event.data;
    match event.event_type.as_str() {
        "assistant.message_delta" => Ok(delta(event)),
        "assistant.message" => Ok(News::Message(Box::new(Whole {
            id: text(data, "messageId").map(str::to_owned),
            text: text(data, "content").unwrap_or_default().to_owned(),
            created_at: event.timestamp.clone(),
            raw: raw(event),
            is_inner: is_inner(event),
        }))),
        "assistant.usage" => Ok(usage(event)),
        "tool.execution_start" => Ok(call(event)),
        "tool.execution_complete" => Ok(result(event)),
        // Only the end of the main agent counts, and in autopilot mode Copilot goes on after it.
        "session.idle" if is_inner(event) || text(data, "mode") == Some("autopilot") => {
            Ok(News::Nothing)
        }
        "session.idle" if data["aborted"] == true => Err(Error::new(ErrorKind::Agent, ABORTED)),
        "session.idle" => Ok(News::End),
        "session.autopilot_stopped" => {
            if request.is_none() || text(data, "requestId") != request {
                return Ok(News::Nothing);
            }
            match text(data, "reason") {
                Some("error") => Err(Error::new(
                    ErrorKind::Agent,
                    "GitHub Copilot autopilot request failed",
                )),
                Some("aborted") => Err(Error::new(ErrorKind::Agent, ABORTED)),
                _ => Ok(News::End),
            }
        }
        "session.error" => {
            let message = text(data, "message").unwrap_or("Unknown error");
            let text = format!("GitHub Copilot session error: {message}");
            Err(Error::new(ErrorKind::Agent, text))
        }
        _ => Ok(News::Nothing),
    }
}

/// A part of Copilot that works for the main one sent this.
pub(crate) fn is_inner(event: &SessionEvent) -> bool {
    event.agent_id.as_ref().is_some_and(|id| !id.is_empty())
}

/// A field with a text that is not empty.
pub(crate) fn text<'a>(data: &'a Value, name: &str) -> Option<&'a str> {
    data.get(name)?.as_str().filter(|text| !text.is_empty())
}

fn raw(event: &SessionEvent) -> Raw {
    Raw::shared(Arc::new(event.clone()))
}

fn part(event: &SessionEvent, role: Option<Role>, contents: Vec<Content>) -> AgentResponseUpdate {
    let raw = raw(event);
    let marked = contents.into_iter().map(|mut content| {
        content.raw = raw.clone();
        content
    });
    AgentResponseUpdate {
        role,
        created_at: Some(event.timestamp.clone()),
        raw: raw.clone(),
        ..AgentResponseUpdate::new(marked.collect())
    }
}

fn delta(event: &SessionEvent) -> News {
    let Some(new) = text(&event.data, "deltaContent") else {
        return News::Nothing;
    };
    let content = Content::text(new).with_merge_mode(MergeMode::Append);
    let mut part = part(event, Some(Role::ASSISTANT), vec![content]);
    let id = text(&event.data, "messageId").map(str::to_owned);
    part.response_id.clone_from(&id);
    part.message_id = id;
    News::Part(Box::new(part))
}

fn usage(event: &SessionEvent) -> News {
    let Some(data) = event.data.as_object() else {
        tracing::warn!(
            "Ignoring GitHub Copilot assistant usage event with unexpected payload type."
        );
        return News::Nothing;
    };
    let count = |name: &str| {
        let value = data.get(name)?;
        // Some counts are no whole numbers, for example the cost.
        value.as_i64().or_else(|| whole(value.as_f64()?))
    };
    let (input, output) = (count("inputTokens"), count("outputTokens"));
    let total = input
        .zip(output)
        .map(|(input, output)| input.saturating_add(output));
    let mut counts = UsageDetails::default();
    let all = [
        (UsageDetails::INPUT, input),
        (UsageDetails::OUTPUT, output),
        (UsageDetails::TOTAL, total),
        (UsageDetails::CACHE_READ, count("cacheReadTokens")),
        (UsageDetails::CACHE_CREATION, count("cacheWriteTokens")),
        (UsageDetails::REASONING, count("reasoningTokens")),
    ];
    let more = MORE_COUNTS.map(|name| (name, count(name)));
    let mut has_counts = false;
    for (name, count) in all.into_iter().chain(more) {
        if let Some(count) = count {
            counts = counts.with(name, count);
            has_counts = true;
        }
    }
    let reason = if data.get("contentFilterTriggered") == Some(&Value::Bool(true)) {
        Some("content_filter")
    } else {
        text(&event.data, "finishReason")
    };
    let model = text(&event.data, "model").map(str::to_owned);
    if !has_counts && reason.is_none() && model.is_none() {
        return News::Nothing;
    }
    let content = has_counts.then(|| Content::usage(counts).with_merge_mode(MergeMode::Append));
    let mut part = part(event, None, content.into_iter().collect());
    part.finish_reason = reason.map(|reason| reason.to_owned().into());
    let property =
        |model: &String| JsonMap::from_iter([("model".to_owned(), model.clone().into())]);
    part.additional_properties = model.as_ref().map(property);
    part.model = model;
    News::Part(Box::new(part))
}

fn whole(value: f64) -> Option<i64> {
    format!("{:.0}", value.trunc()).parse().ok()
}

/// Copilot runs its tools itself, so the framework must not run this call again.
fn call(event: &SessionEvent) -> News {
    let data = &event.data;
    let arguments = match data.get("arguments") {
        None | Some(Value::Null) => None,
        Some(Value::Object(arguments)) => Some(arguments.clone()),
        Some(other) => Some(JsonMap::from_iter([("value".to_owned(), other.clone())])),
    };
    let id = text(data, "toolCallId").unwrap_or_default();
    let name = text(data, "toolName").unwrap_or_default();
    let has_arguments = arguments.is_some();
    let mut content = Content::function_call(id, name, arguments.unwrap_or_default())
        .with_merge_mode(MergeMode::Replace);
    if let ContentKind::FunctionCall(call) = &mut content.kind {
        call.hosted = true;
        if !has_arguments {
            call.arguments = None;
        }
    }
    News::Part(Box::new(part(event, Some(Role::ASSISTANT), vec![content])))
}

fn result(event: &SessionEvent) -> News {
    let data = &event.data;
    let output = text(&data["result"], "content").unwrap_or_default();
    let id = text(data, "toolCallId").unwrap_or_default();
    let mut content = Content::function_result(id, output);
    if data["success"] == false
        && let ContentKind::FunctionResult(result) = &mut content.kind
    {
        let error = &data["error"];
        let known = error.as_str().or_else(|| text(error, "message"));
        result.exception = Some(known.unwrap_or("Tool execution failed").to_owned());
    }
    News::Part(Box::new(part(event, Some(Role::TOOL), vec![content])))
}

//! One choice of an answer: a whole message, or the next piece of it.

use agent_framework_core::types::{
    Arguments, Content, FinishReason, FunctionCall, JsonMap, MergeMode, ReasoningContent, Result,
};
use serde_json::Value;

use super::CompletionDialect;
use crate::request::calls::json_text;
use crate::response::json::{Fields, Props, arguments, is_said};
use crate::response::text::refusal;

/// The contents of a choice.
///
/// `piece`: the choice is a part of a stream, and this is its number.
pub(super) fn contents(
    message: &Value,
    piece: Option<i64>,
    dialect: &dyn CompletionDialect,
) -> Result<Vec<Content>> {
    let mode = piece.map(|_| MergeMode::Append);
    let mark = |mut content: Content| {
        content.merge_mode = mode;
        content
    };
    let mut out = Vec::new();
    let field = dialect.reasoning_field();
    // The model thinks before it answers, so a reader sees it first.
    if let Some(text) = field.and_then(|field| message.filled(field)) {
        out.push(mark(Content::reasoning(text)));
    }
    // A list in place of the text is not of this API. A dialect can read it.
    let text = message
        .filled("content")
        .map(|text| mark(Content::text(text)));
    let refused = message.filled("refusal");
    let refused = refused.map(|text| refusal(mark(Content::text(text))));
    let calls = message.list("tool_calls").iter();
    // A stream brings an unknown call in pieces too. `UnknownCalls` joins them.
    let unknown = |tool: &Value| super::unknown::content(tool).filter(|_| piece.is_none());
    let calls = calls.filter_map(|tool| call(tool, piece).or_else(|| unknown(tool)));
    let calls = calls.map(mark);
    if piece.is_some() {
        out.extend(calls);
        out.extend(text.into_iter().chain(refused));
    } else {
        out.extend(text.into_iter().chain(refused));
        out.extend(calls);
    }
    if let Some(details) = message.field("reasoning_details").filter(|it| is_said(it)) {
        out.push(mark(Content::from(ReasoningContent {
            protected_data: Some(json_text(details)),
            ..ReasoningContent::default()
        })));
    }
    dialect.contents(message, &mut out)?;
    Ok(out)
}

/// A call of a function. Another kind of tool has no `function`.
fn call(tool: &Value, piece: Option<i64>) -> Option<Content> {
    let function = tool.field("function")?;
    let mut content = Content::from(FunctionCall::new(
        tool.text("id").unwrap_or_default(),
        function.text("name").unwrap_or_default(),
        arguments(function.field("arguments")).unwrap_or_else(|| Arguments::Text(String::new())),
    ));
    // Pieces of several calls can come in turns. Only the number says to which call a piece belongs.
    if let (Some(index), Some(choice)) = (tool.number("index"), piece) {
        content.additional_properties = Props::default()
            .both("tool_call_index", index)
            .both("tool_call_choice_index", choice)
            .build();
    }
    Some(content)
}

/// Why the model stopped. An old service has its own name for a call.
pub(super) fn finish_reason(choice: &Value) -> Option<FinishReason> {
    Some(match choice.filled("finish_reason")? {
        "function_call" => FinishReason::TOOL_CALLS,
        other => other.to_owned().into(),
    })
}

/// What an answer has besides its messages.
pub(super) fn properties(body: Option<&str>, logprobs: Option<&Value>) -> JsonMap {
    let fingerprint = body.map(|text| ("system_fingerprint".to_owned(), text.into()));
    let logprobs = logprobs.map(|value| ("logprobs".to_owned(), value.clone()));
    fingerprint.into_iter().chain(logprobs).collect()
}

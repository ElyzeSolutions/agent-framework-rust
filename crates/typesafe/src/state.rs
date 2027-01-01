//! What the model sees of a conversation.

use std::collections::BTreeSet;

use agent_framework_core::types::{
    Arguments, Content, ContentKind, Error, FunctionResult, JsonMap, Message, Role,
};
use agent_framework_core::{ChatRequest, Instructions};
use serde_json::{Value, json};

use crate::errors::wrong_request;
use crate::plan::PreviousCalls;
use crate::{Answer, SystemOneResponse};

/// The conversation as the JSON that the questions are about.
///
/// # Errors
///
/// There is no text, or a content that the service cannot read, for example an image.
pub fn state(request: &ChatRequest) -> Result<Value, Error> {
    let mut messages = Vec::new();
    for (at, message) in request.messages.visible().enumerate() {
        refuse_others(at, message)?;
        let contents = message.contents.iter().filter_map(|content| {
            let content = match &content.kind {
                ContentKind::Text(text) if !text.text.is_empty() => {
                    json!({"type": "text", "text": text.text})
                }
                ContentKind::Reasoning(reasoning) => {
                    let text = reasoning.text.as_ref().filter(|text| !text.is_empty())?;
                    json!({"type": "text_reasoning", "text": text})
                }
                ContentKind::FunctionCall(call) => json!({
                    "type": "function_call",
                    "call_id": call.call_id,
                    "name": call.name,
                    "arguments": call.arguments.as_ref().map(Arguments::to_map),
                }),
                ContentKind::FunctionResult(result) => return Some(function_result(result)),
                _ => return None,
            };
            Some(Ok(content))
        });
        let contents = contents.collect::<Result<Vec<_>, _>>()?;
        if !contents.is_empty() {
            messages.push(json!({"role": message.role.as_str(), "contents": contents}));
        }
    }
    if messages.is_empty() {
        let text = "TypeSafe requires at least one non-empty text message.";
        return Err(wrong_request(text));
    }
    let mut state = JsonMap::from_iter([("messages".to_owned(), messages.into())]);
    match &request.options.instructions {
        None => {}
        Some(Instructions::Text(text)) => {
            if !text.is_empty() {
                state.insert("instructions".to_owned(), text.as_str().into());
            }
        }
        Some(Instructions::Parts(_)) => {
            return Err(wrong_request("TypeSafe instructions must be a string."));
        }
    }
    Ok(state.into())
}

fn refuse_others(at: usize, message: &Message) -> Result<(), Error> {
    let is_other = |content: &&Content| {
        !matches!(
            content.kind,
            ContentKind::Text(_)
                | ContentKind::Reasoning(_)
                | ContentKind::FunctionCall(_)
                | ContentKind::FunctionResult(_)
        )
    };
    let others = message.contents.iter().filter(is_other);
    let others: BTreeSet<_> = others.map(Content::type_name).collect();
    if others.is_empty() {
        return Ok(());
    }
    let others = others.into_iter().collect::<Vec<_>>().join(", ");
    let text = format!(
        "TypeSafe only supports text, reasoning summaries, and function call/result content; message {at} contains: {others}."
    );
    Err(wrong_request(text))
}

fn function_result(result: &FunctionResult) -> Result<Value, Error> {
    let mut items = Vec::new();
    for item in result.items.iter().flatten() {
        let ContentKind::Text(text) = &item.kind else {
            let kind = item.type_name();
            let text = format!(
                "TypeSafe function results support text items only; received unsupported '{kind}' content."
            );
            return Err(wrong_request(text));
        };
        items.push(json!({"type": "text", "text": text.text}));
    }
    let mut out = JsonMap::from_iter([
        ("type".to_owned(), "function_result".into()),
        ("call_id".to_owned(), result.call_id.as_str().into()),
        ("result".to_owned(), json!(result.result)),
    ]);
    if !items.is_empty() {
        out.insert("items".to_owned(), items.into());
    }
    Ok(out.into())
}

/// The contents after the last message of the person, in their order.
fn this_turn(request: &ChatRequest) -> Vec<&Content> {
    let mut turn = Vec::new();
    for message in request.messages.visible() {
        if message.role == Role::USER {
            turn.clear();
        } else {
            turn.extend(&message.contents);
        }
    }
    turn
}

/// The calls of this turn by the names of their tools.
pub(crate) fn previous_calls(request: &ChatRequest) -> PreviousCalls {
    let mut calls = PreviousCalls::new();
    let all = this_turn(request).into_iter();
    for call in all.filter_map(Content::as_function_call) {
        if !call.name.is_empty() {
            let arguments = call.arguments.as_ref().map(Arguments::to_map);
            let calls = calls.entry(call.name.clone()).or_default();
            calls.push(arguments.unwrap_or_default());
        }
    }
    calls
}

/// The text of an answer: the results of the tools in this turn and the decisions, one per line. Without a result it is the JSON.
pub(crate) fn text(request: &ChatRequest, answer: &SystemOneResponse) -> Result<String, Error> {
    let results = this_turn(request).into_iter();
    let results = results.filter_map(Content::as_function_result);
    let results = results.filter_map(|result| match &result.result {
        Some(Value::String(text)) => Some(unwrapped(text)),
        _ => None,
    });
    let mut lines: Vec<_> = results.collect();
    if lines.is_empty() {
        return Ok(serde_json::to_string(answer)?);
    }
    lines.extend(answer.answers.iter().filter_map(|(name, answer)| {
        Some(match answer {
            Answer::Choice { choice, .. } => format!("{name}: {choice}"),
            Answer::Score { score, .. } => format!("{name}: {}", short_number(*score)),
            _ => return None,
        })
    }));
    Ok(lines.join("\n"))
}

/// The servers of MCP often put a text into `{"result": ...}`.
fn unwrapped(text: &str) -> String {
    let inner = || {
        let map: JsonMap = serde_json::from_str(text).ok()?;
        let inner = map.get("result").filter(|_| map.len() == 1)?;
        inner.as_str().map(str::to_owned)
    };
    inner().unwrap_or_else(|| text.to_owned())
}

/// A score with six digits and without zeros at the end, as Python writes it with `:g`.
fn short_number(number: f64) -> String {
    let rounded = format!("{number:.5e}");
    let parts = rounded.split_once('e');
    let Some((digits, place)) =
        parts.and_then(|(digits, place)| Some((digits, place.parse::<i32>().ok()?)))
    else {
        return number.to_string();
    };
    let short = |text: &str| {
        let text = if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.')
        } else {
            text
        };
        text.to_owned()
    };
    match usize::try_from(5 - place) {
        Ok(decimals) if place >= -4 => short(&format!("{number:.decimals$}")),
        _ => {
            let sign = if place < 0 { '-' } else { '+' };
            format!("{}e{sign}{:02}", short(digits), place.unsigned_abs())
        }
    }
}

//! Turns the answers of Ollama into answers of the framework.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{
    ChatResponse, ChatResponseJoiner, ChatResponseUpdate, Content, Error, ErrorKind, FinishReason,
    FunctionCall, MergeMode, Message, Raw, Result, Role, UsageDetails,
};
use agent_framework_core::{ChatStream, confirm_answer, is_local_call};
use agent_framework_transport::{Body, LineReader};
use futures_util::StreamExt as _;
use serde_json::Value;

use crate::errors::Failure;

const LONGEST_BODY: usize = 64 * 1024 * 1024;

/// An answer, or one line of a stream, as Ollama sent it. It has what the framework has no field for, for example `load_duration`.
#[derive(Clone, PartialEq)]
pub struct OllamaAnswer(pub Arc<Value>);

/// An answer holds the words of a conversation, so only its name is shown.
impl fmt::Debug for OllamaAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OllamaAnswer(..)")
    }
}

/// Reads an answer that comes in one piece.
pub(crate) async fn read_whole(body: Body, failure: Failure) -> Result<ChatResponse> {
    let body = body.read(LONGEST_BODY).await;
    let body = body.map_err(|error| failure.no_answer(error))?;
    let answer = parse(&body, failure)?;
    let mut contents = contents(&answer, false);
    let has_calls = contents.iter().any(is_local_call);
    if !fits_call(&answer) {
        contents.iter_mut().for_each(withhold);
    }
    let message = Message::new(Role::ASSISTANT, contents);
    Ok(ChatResponse {
        model: field(&answer, "model"),
        created_at: field(&answer, "created_at"),
        finish_reason: finish_reason(&answer, has_calls),
        usage_details: usage(&answer),
        raw: Raw::new(OllamaAnswer(Arc::new(answer))),
        ..ChatResponse::new(vec![message])
    })
}

/// Reads an answer line by line.
pub(crate) fn read_stream(mut body: Body, failure: Failure) -> ChatStream {
    ChatStream::generate(move |out| async move {
        let mut joiner = ChatResponseJoiner::new();
        let mut reader = LineReader::default();
        let mut lines = Vec::new();
        // The calls that a reader has already.
        let mut calls = Vec::new();
        let mut is_open = true;
        let mut goes_on = false;
        while is_open {
            if let Some(part) = body.next().await {
                let part = part.map_err(|error| failure.no_answer(error))?;
                let read = reader.read(&part, |line| lines.push(line.to_vec()));
                read.map_err(|error| failure.no_answer(error))?;
            } else {
                reader.finish(|line| lines.push(line.to_vec()));
                is_open = false;
            }
            for line in lines.drain(..) {
                if line.trim_ascii().is_empty() {
                    continue;
                }
                let line = parse(&line, failure)?;
                goes_on = line.get("done") == Some(&Value::Bool(false));
                let (update, is_done) = update(line, &mut calls);
                joiner.push(update.clone())?;
                out.send(update).await;
                if is_done {
                    // What comes after the last line changes nothing, also when it came in the same part.
                    is_open = false;
                    break;
                }
            }
        }
        // The last line says that more must come, so the answer was cut. A line can also say nothing about it.
        confirm_answer(joiner.finish()?, !goes_on)
    })
}

fn parse(text: &[u8], failure: Failure) -> Result<Value> {
    let value = serde_json::from_slice(text).map_err(|error| {
        let text = format!("{}: the answer has an unknown form: {error}", failure.1);
        Error::new(ErrorKind::ChatClientInvalidResponse, text).with_source(error)
    })?;
    failure.inside(&value).map_or(Ok(value), Err)
}

/// One line of a stream, and whether it is the last one.
fn update(line: Value, calls: &mut Vec<Content>) -> (ChatResponseUpdate, bool) {
    let mut contents = contents(&line, true);
    calls.extend(contents.iter().filter(|it| is_local_call(it)).cloned());
    let is_done = line.get("done") == Some(&Value::Bool(true));
    let mut reason = None;
    // Only the last line has the final counts and the real reason.
    if is_done {
        let usage = usage(&line).map(Content::usage);
        contents.extend(usage.map(|usage| usage.with_merge_mode(MergeMode::Replace)));
        reason = finish_reason(&line, !calls.is_empty());
        if !fits_call(&line) {
            // The same calls again, so that a reader of the updates also learns that they must not run.
            contents.retain(|content| !is_local_call(content));
            calls.iter_mut().for_each(withhold);
            contents.append(calls);
        }
    }
    let update = ChatResponseUpdate {
        role: Some(Role::ASSISTANT),
        model: field(&line, "model"),
        created_at: field(&line, "created_at"),
        finish_reason: reason,
        raw: Raw::new(OllamaAnswer(Arc::new(line))),
        ..ChatResponseUpdate::new(contents)
    };
    (update, is_done)
}

fn contents(answer: &Value, streamed: bool) -> Vec<Content> {
    let Some(message) = answer.get("message") else {
        return Vec::new();
    };
    let joined = |content: Content| {
        if streamed {
            content.with_merge_mode(MergeMode::Append)
        } else {
            content
        }
    };
    let mut contents = Vec::new();
    contents.extend(text(message, "thinking").map(|text| joined(Content::reasoning(text))));
    contents.extend(text(message, "content").map(|text| joined(Content::text(text))));
    contents.extend(calls(answer).map(|call| {
        // Ollama gives no id that a later request could use, and two calls of one tool must differ.
        let id = uuid::Uuid::new_v4().to_string();
        let name = text(call, "name").unwrap_or_default();
        let arguments = call.get("arguments").and_then(Value::as_object);
        let mut call = FunctionCall::new(id, name, arguments.cloned().unwrap_or_default());
        if streamed {
            // With the id of the framework, a later update finds its call also inside of the tool loop.
            call.id = Some(call.call_id.clone());
            Content::from(call).with_merge_mode(MergeMode::Replace)
        } else {
            call.into()
        }
    }));
    contents
}

fn calls(answer: &Value) -> impl Iterator<Item = &Value> {
    let calls = answer
        .pointer("/message/tool_calls")
        .and_then(Value::as_array);
    let calls = calls.into_iter().flatten();
    calls.filter_map(|call| call.get("function").filter(|call| call.is_object()))
}

/// Ollama says `stop` also when the model wants to call a tool.
fn finish_reason(answer: &Value, has_calls: bool) -> Option<FinishReason> {
    if has_calls && fits_call(answer) {
        return Some(FinishReason::TOOL_CALLS);
    }
    text(answer, "done_reason").map(|reason| reason.to_owned().into())
}

/// True when the reason for the end lets the calls of the answer run. A limit does not: the model wanted to say more.
fn fits_call(answer: &Value) -> bool {
    matches!(
        text(answer, "done_reason"),
        None | Some("stop" | "tool_calls")
    )
}

/// Keeps a call for the reader and says that nobody must run it.
fn withhold(content: &mut Content) {
    if let Some(call) = content.as_function_call_mut() {
        call.informational_only = true;
    }
}

fn usage(answer: &Value) -> Option<UsageDetails> {
    let count = |name| answer.get(name).and_then(Value::as_i64);
    let (input, output) = (count("prompt_eval_count"), count("eval_count"));
    let total = input
        .zip(output)
        .map(|(one, other)| one.saturating_add(other));
    let counts = [
        (UsageDetails::INPUT, input),
        (UsageDetails::OUTPUT, output),
        (UsageDetails::TOTAL, total),
    ];
    let counts = counts
        .into_iter()
        .filter_map(|(name, count)| Some((name, count?)));
    let counts: Vec<_> = counts.collect();
    (!counts.is_empty()).then(|| counts.into_iter().collect())
}

/// A text field. An empty text counts as missing.
fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    let text = value.get(name)?.as_str()?;
    Some(text).filter(|text| !text.is_empty())
}

fn field(value: &Value, name: &str) -> Option<String> {
    text(value, name).map(str::to_owned)
}

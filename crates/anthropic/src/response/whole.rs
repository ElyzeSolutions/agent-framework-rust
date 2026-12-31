//! Reads a whole answer.

use std::fmt;

use agent_framework_core::types::{ChatResponse, Content, Message, Raw, Result, Role};
use http::StatusCode;

use super::errors::{ServiceError, failed, invalidated, unreadable};
use super::events::finish_reason;
use super::json::{Fields, RawJson};
use super::{AnswerContext, blocks, usage};

pub(super) fn read(json: &RawJson, context: &AnswerContext) -> Result<ChatResponse> {
    let mut answer = json.parse()?;
    if answer.kind() == "error"
        || (answer.field("content").is_none() && answer.text("id").is_none())
    {
        // A gateway can send an error with a status of success.
        return Err(if answer.field("error").is_some() {
            failed(ServiceError {
                status: Some(StatusCode::OK),
                headers: context.headers.clone(),
                ..ServiceError::read(&answer)
            })
        } else {
            unreadable(NotAnAnswer)
        });
    }
    let list = answer.get_mut("content").map(serde_json::Value::take);
    let list = match list {
        Some(serde_json::Value::Array(list)) => list,
        _ => Vec::new(),
    };
    let shell = context.local_shell.as_deref();
    let contents: Vec<_> = list
        .into_iter()
        .map(|block| blocks::whole(block, shell))
        .collect();
    if answer.text("stop_reason") != Some("tool_use") && contents.iter().any(is_local_call) {
        return Err(invalidated());
    }
    let mut message = Message::new(Role::ASSISTANT, contents);
    message.message_id = answer.name("id");
    Ok(ChatResponse {
        messages: vec![message],
        response_id: answer.name("id"),
        model: answer.name("model"),
        finish_reason: finish_reason(&answer),
        usage_details: usage::read(answer.field("usage")),
        raw: Raw::new(json.clone()),
        ..ChatResponse::default()
    })
}

/// A call that this program must run. It must be complete.
pub(super) fn is_local_call(content: &Content) -> bool {
    let call = content.as_function_call();
    call.is_some_and(|call| !call.informational_only)
}

#[derive(Debug)]
struct NotAnAnswer;

impl fmt::Display for NotAnAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the body has no id and no content")
    }
}

impl std::error::Error for NotAnAnswer {}

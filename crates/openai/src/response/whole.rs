//! Reads a whole answer.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{ChatResponse, Content, ContentKind, Message, Raw, Result, Role};
use agent_framework_core::{confirm_end, is_local_call};
use http::StatusCode;
use serde_json::Value;

use super::citations::add_search_documents;
use super::computer::close_computer_calls;
use super::errors::{error_of, failed, unreadable};
use super::items::Items;
use super::json::{Fields, RawJson};
use super::lifecycle::Reply;
use super::{AnswerContext, contents_of};

pub(super) fn read(json: &RawJson, context: &AnswerContext) -> Result<ChatResponse> {
    json.tolerant(|json| read_once(json, context))
}

fn read_once(json: &RawJson, context: &AnswerContext) -> Result<ChatResponse> {
    let mut reply: Reply<Value> = json.parse()?;
    if reply.id.is_none() && reply.output.is_none() {
        // A gateway can send an error with a status of success.
        return Err(
            match reply.error.as_ref().filter(|error| !error.is_null()) {
                Some(error) => {
                    let mut cause = error_of(error);
                    cause.status = Some(StatusCode::OK);
                    failed(cause)
                }
                None => unreadable(NotAnAnswer),
            },
        );
    }
    let mut response = ChatResponse {
        conversation_id: reply.conversation_id(context.store),
        created_at: reply.created_at(),
        finish_reason: reply.finish_reason(),
        usage_details: reply.usage(),
        continuation_token: reply.token().filter(|_| reply.is_running()),
        additional_properties: reply.metadata.take().unwrap_or_default(),
        raw: Raw::new(json.clone()),
        ..ChatResponse::default()
    };
    response.raw.append(Raw::new(reply.facts(&context.headers)));
    let mut items = Items::new(context);
    for item in reply.output.take().into_iter().flatten().map(Arc::new) {
        let is_message = item.kind() == "message";
        // The last text decides. A caller finds the values of each text at the text itself.
        let logprobs = item.list("content").iter().rev();
        let mut logprobs = logprobs.filter_map(|part| part.field("logprobs"));
        let logprobs = logprobs.find(|value| value.as_array().is_some_and(|it| !it.is_empty()));
        if let Some(logprobs) = logprobs.filter(|_| is_message) {
            let props = &mut response.additional_properties;
            props.insert("logprobs".to_owned(), logprobs.clone());
        }
        let id = item.name("id").filter(|_| is_message);
        add(&mut response.messages, id, items.whole(&item)?);
        let phase = item.name("phase").filter(|_| is_message);
        if let (Some(phase), Some(message)) = (phase, response.messages.last_mut()) {
            message.set_phase(&phase.into());
        }
    }
    if response.messages.is_empty() {
        add(&mut response.messages, None, Vec::new());
    }
    close_computer_calls(contents_of(&mut response.messages));
    add_search_documents(&mut response.messages);
    let (is_running, reason) = (reply.is_running(), reply.end_reason(None));
    response.response_id = reply.id;
    response.model = context.served_model().or(reply.model);
    if let Some(hook) = &context.hook {
        hook.answer(json, &mut response)?;
    }
    if is_running {
        // The complete answer brings the same calls again. Until then a caller only sees them.
        contents_of(&mut response.messages).for_each(withhold);
    } else if contents_of(&mut response.messages).any(|content| is_local_call(content)) {
        confirm_end(reason.as_ref(), true)?;
    }
    Ok(response)
}

/// Says that nobody must run a call.
fn withhold(content: &mut Content) {
    match &mut content.kind {
        ContentKind::FunctionCall(call) => call.informational_only = true,
        ContentKind::ComputerCall(call) => call.informational_only = true,
        _ => {}
    }
}

/// Adds contents to the last message. Only another message of the service starts a new one, so the reasoning and the calls around a
/// message belong to it.
fn add(messages: &mut Vec<Message>, id: Option<String>, contents: Vec<Content>) {
    let differs =
        |last: &Message| id.is_some() && last.message_id.is_some() && last.message_id != id;
    if messages.last().is_none_or(differs) {
        messages.push(Message::new(Role::ASSISTANT, Vec::new()));
    }
    if let Some(last) = messages.last_mut() {
        last.message_id = id.or(last.message_id.take());
        last.contents.extend(contents);
    }
}

#[derive(Debug)]
struct NotAnAnswer;

impl fmt::Display for NotAnAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the body has no id and no output")
    }
}

impl std::error::Error for NotAnAnswer {}

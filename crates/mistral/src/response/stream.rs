//! Reads an answer event by event.

use std::sync::Arc;

use agent_framework_core::types::{
    ChatResponseJoiner, ChatResponseUpdate, Content, MergeMode, Raw, Role,
};
use agent_framework_core::{ChatStream, confirm_answer, confirm_end};
use agent_framework_transport::{Body, EventReader};
use futures_util::StreamExt as _;
use serde_json::Value;

use super::calls::OpenCalls;
use super::{MistralAnswer, choices, created_at, field, finish_reason, parse, texts, usage};
use crate::errors::Failure;

pub(crate) fn read(mut body: Body, failure: Failure) -> ChatStream {
    ChatStream::generate(move |out| async move {
        let mut joiner = ChatResponseJoiner::new();
        let mut reader = EventReader::default();
        let mut events = Vec::new();
        let mut calls = OpenCalls::default();
        let mut has_events = false;
        let mut is_open = true;
        // The service sends a mark after the last event.
        let mut is_complete = false;
        while is_open {
            if let Some(part) = body.next().await {
                let part = part.map_err(|error| failure.no_answer(error))?;
                let read = reader.read(&part, &mut events);
                read.map_err(|error| failure.no_answer(error))?;
            } else {
                events.extend(reader.finish());
                is_open = false;
            }
            has_events |= !events.is_empty();
            for event in events.drain(..) {
                let data = event.data.trim_ascii();
                if data == b"[DONE]" {
                    // What goes wrong after the end changes nothing.
                    is_open = false;
                    is_complete = true;
                    break;
                }
                if data.is_empty() {
                    continue;
                }
                let update = update(parse(data, failure)?, &mut calls);
                joiner.push(update.clone())?;
                out.send(update).await;
            }
        }
        if !has_events {
            // The page of a gateway is no answer, also with the status of a success.
            return Err(failure.invalid("the stream has no event"));
        }
        let rest = calls.finish();
        if !rest.is_empty() {
            // They are open because no reason for the end came after them. Without the mark they can be cut.
            confirm_end(joiner.response().finish_reason.as_ref(), is_complete)?;
            let update = ChatResponseUpdate {
                role: Some(Role::ASSISTANT),
                ..ChatResponseUpdate::new(rest)
            };
            joiner.push(update.clone())?;
            out.send(update).await;
        }
        confirm_answer(joiner.finish()?, is_complete)
    })
}

fn update(event: Value, calls: &mut OpenCalls) -> ChatResponseUpdate {
    let mut contents = Vec::new();
    let mut reason = None;
    // With the option `n` a service sends other answers too. Their parts must not come into this one.
    let is_first =
        |choice: &&Value| matches!(choice.get("index").and_then(Value::as_i64), None | Some(0));
    if let Some(choice) = choices(&event).iter().find(is_first) {
        if let Some(delta) = choice.get("delta") {
            contents = texts(delta, true);
            let pieces = delta.get("tool_calls").and_then(Value::as_array);
            let pieces = pieces.into_iter().flatten();
            contents.extend(pieces.filter_map(|piece| calls.add(piece)));
        }
        reason = finish_reason(choice);
        if reason.is_some() {
            contents.extend(calls.finish());
        }
    }
    let usage = usage::details(&event).map(Content::usage);
    contents.extend(usage.map(|usage| usage.with_merge_mode(MergeMode::Replace)));
    ChatResponseUpdate {
        role: Some(Role::ASSISTANT),
        response_id: field(&event, "id"),
        model: field(&event, "model"),
        created_at: created_at(&event),
        finish_reason: reason,
        additional_properties: usage::metadata(&event),
        raw: Raw::new(MistralAnswer(Arc::new(event))),
        ..ChatResponseUpdate::new(contents)
    }
}

//! Gives each call of an answer an id of the framework, before anybody sees it.
//!
//! A provider can use a `call_id` again, or send none. So approvals, results and records use the id of the framework.

use std::collections::HashMap;

use agent_framework_core::types::{
    Arguments, ChatResponse, ChatResponseJoiner, ChatResponseUpdate, FunctionCall, Result,
};
use agent_framework_core::{BoxFuture, ChatStream, StreamWatch};

use super::read::identify_calls;
use crate::contents::{is_actionable, new_call_id, warn_empty_call_id};

/// Marks the calls in the updates and in the final answer. All fragments of one call get one id, and the final answer has the same.
pub(super) fn with_identity(reply: ChatStream) -> ChatStream {
    reply.watch(Marker::default())
}

#[derive(Default)]
struct Marker {
    known: HashMap<String, Known>,
    last: Option<Known>,
    /// The answer from the marked updates. The client joins its own copies, which have no ids. With two calls under one `call_id`
    /// it cannot keep them apart.
    joiner: ChatResponseJoiner,
    /// A call got its id here. When the client gave all ids itself, its own answer has them too and stays as it is.
    has_new_ids: bool,
    is_broken: bool,
}

#[derive(Clone)]
struct Known {
    id: String,
    call_id: String,
    /// The name, when a fragment had one.
    name: String,
}

impl StreamWatch<ChatResponseUpdate, ChatResponse> for Marker {
    fn update(
        &mut self,
        mut update: ChatResponseUpdate,
    ) -> BoxFuture<'_, Result<ChatResponseUpdate>> {
        for content in &mut update.contents {
            if is_actionable(content)
                && let Some(call) = content.as_function_call_mut()
            {
                self.mark(call);
            }
        }
        if self.joiner.push(update.clone()).is_err() {
            self.is_broken = true;
        }
        Box::pin(std::future::ready(Ok(update)))
    }

    fn end(&mut self, end: Result<ChatResponse>) -> BoxFuture<'_, Result<ChatResponse>> {
        let joiner = std::mem::take(&mut self.joiner);
        let is_joined = self.has_new_ids && !self.is_broken;
        let end = end.map(|mut response| {
            if is_joined && let Ok(joined) = joiner.finish() {
                response.messages = joined.messages;
            }
            identify_calls(&mut response);
            response
        });
        Box::pin(std::future::ready(end))
    }
}

impl Marker {
    /// Finds the call that a fragment belongs to, or starts a new one. An id that the provider gave always stays.
    fn mark(&mut self, call: &mut FunctionCall) {
        let had_id = call.id.is_some();
        self.has_new_ids |= !had_id;
        let known = self.find(call);
        let is_new = known.is_none();
        let known = known.unwrap_or_else(|| {
            let id = call.id.clone().unwrap_or_else(new_call_id);
            // A call with an id of its own gets its `call_id` later, when the loop reads the complete answer.
            let call_id = if had_id { String::new() } else { id.clone() };
            Known {
                id,
                call_id,
                name: String::new(),
            }
        });
        let id = call.id.get_or_insert(known.id).clone();
        let call_id = if call.call_id.is_empty() {
            known.call_id
        } else {
            call.call_id.clone()
        };
        if call.call_id.is_empty() && !had_id {
            call.call_id.clone_from(&call_id);
            if is_new {
                warn_empty_call_id();
            }
        }
        let mut now = Known {
            id,
            call_id,
            name: call.name.clone(),
        };
        if !now.call_id.is_empty() {
            if now.name.is_empty()
                && let Some(before) = self.known.get(&now.call_id)
            {
                now.name.clone_from(&before.name);
            }
            self.known.insert(now.call_id.clone(), now.clone());
        }
        self.last = Some(now);
    }

    fn find(&self, call: &FunctionCall) -> Option<Known> {
        if call.call_id.is_empty() {
            // Only a fragment without any mark continues the call before it.
            return self.last.clone().filter(|_| call.name.is_empty());
        }
        let known = self.known.get(&call.call_id)?;
        // A complete call under a used `call_id` is a second call.
        let is_other = call.id.is_none()
            && !call.name.is_empty()
            && (known.name != call.name || matches!(call.arguments, Some(Arguments::Map(_))));
        (!is_other).then(|| known.clone())
    }
}

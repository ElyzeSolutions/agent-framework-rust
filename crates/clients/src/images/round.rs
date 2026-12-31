//! One answer of the model: finds the image calls in it, and shows them as the tool of a service.

use std::collections::BTreeSet;

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, ContentKind, FinishReason, FunctionCall, Message,
    Role, ToolOutput,
};

use super::tools::{Made, is_ours, is_silent};

/// The parts of one answer that came so far.
#[derive(Default)]
pub(super) struct Round {
    /// The ids of the image calls that the reader saw.
    shown: BTreeSet<String>,
    /// The last call is one of ours. A later part of a call can come without a name and without an id.
    is_last_ours: bool,
    /// The last update that came, without its contents: the results belong to the same message.
    last: ChatResponseUpdate,
    finish_reason: Option<FinishReason>,
}

impl Round {
    /// Shows a part of the answer. An update that has only hidden parts disappears.
    pub(super) fn show(&mut self, mut update: ChatResponseUpdate) -> Option<ChatResponseUpdate> {
        let count = update.contents.len();
        update.contents.retain_mut(|content| self.keep(content));
        let is_empty = update.contents.is_empty() && count > 0;
        if !self.shown.is_empty() || self.is_last_ours {
            // The answer does not end here: the images come first.
            self.finish_reason = update.finish_reason.take().or(self.finish_reason.take());
        }
        self.last = ChatResponseUpdate {
            role: update.role.clone(),
            author_name: update.author_name.clone(),
            response_id: update.response_id.clone(),
            message_id: update.message_id.clone(),
            model: update.model.clone(),
            ..ChatResponseUpdate::default()
        };
        let says_more = update.finish_reason.is_some() || update.conversation_id.is_some();
        (!is_empty || says_more).then_some(update)
    }

    fn keep(&mut self, content: &mut Content) -> bool {
        let ContentKind::FunctionCall(call) = &content.kind else {
            return true;
        };
        if !call.name.is_empty() {
            self.is_last_ours = is_ours(&call.name);
        } else if !call.call_id.is_empty() {
            self.is_last_ours = self.shown.contains(&call.call_id);
        }
        if !self.is_last_ours {
            return true;
        }
        let is_new = !call.name.is_empty() && self.shown.insert(call.call_id.clone());
        let is_shown = is_new && !is_silent(&call.name);
        if is_shown {
            *content = shown(call);
        }
        is_shown
    }

    /// The images for a reader of the stream. `is_end`: no other answer of the model comes after them.
    pub(super) fn results(&mut self, made: &[Made], is_end: bool) -> ChatResponseUpdate {
        ChatResponseUpdate {
            contents: contents(made).collect(),
            role: Some(Role::ASSISTANT),
            finish_reason: self.finish_reason.take().filter(|_| is_end),
            ..std::mem::take(&mut self.last)
        }
    }
}

fn shown(call: &FunctionCall) -> Content {
    Content::image_generation_call(call.call_id.clone())
}

fn contents(made: &[Made]) -> impl Iterator<Item = Content> {
    let made = made.iter().filter(|made| !made.is_silent);
    made.map(|made| {
        let output = if made.images.is_empty() {
            ToolOutput::from(made.text.as_str())
        } else {
            made.images.clone().into()
        };
        Content::image_generation_result(made.call_id.clone(), output)
    })
}

fn calls(response: &ChatResponse) -> impl Iterator<Item = &FunctionCall> {
    let contents = response
        .messages
        .iter()
        .flat_map(|message| &message.contents);
    contents.filter_map(|content| match &content.kind {
        ContentKind::FunctionCall(call) if !call.informational_only && !call.hosted => Some(call),
        _ => None,
    })
}

pub(super) fn image_calls(response: &ChatResponse) -> Vec<FunctionCall> {
    let calls = calls(response).filter(|call| is_ours(&call.name));
    calls.cloned().collect()
}

pub(super) fn has_other_calls(response: &ChatResponse) -> bool {
    calls(response).any(|call| !is_ours(&call.name))
}

/// Shows the calls of an answer as the ones of a service.
pub(super) fn hide_calls(response: &mut ChatResponse) {
    for message in &mut response.messages {
        message.contents.retain_mut(|content| {
            let ContentKind::FunctionCall(call) = &content.kind else {
                return true;
            };
            if !is_ours(&call.name) {
                return true;
            }
            let is_shown = !is_silent(&call.name);
            *content = shown(call);
            is_shown
        });
    }
    response
        .messages
        .retain(|message| !message.contents.is_empty());
}

/// Puts the images behind the calls.
pub(super) fn add_results(response: &mut ChatResponse, made: &[Made]) {
    let mut new = contents(made).peekable();
    if new.peek().is_none() {
        return;
    }
    match response.messages.last_mut() {
        Some(message) => message.contents.extend(new),
        None => response
            .messages
            .push(Message::new(Role::ASSISTANT, new.collect())),
    }
}

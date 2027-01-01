//! Gives each call of an answer an id of the framework, before anybody sees it.
//!
//! A provider can use a `call_id` again, or send none. So approvals, results and records use the id of the framework.
//!
//! A stream sends a call in parts. A part continues the open call with its `call_id`. When the arguments of that call are complete, the
//! next arguments are a second call, also when both are equal. A service can also say a finished call again as a whole. That is no
//! second call: the part has [`MergeMode::Replace`], or it repeats arguments that came in several parts before.

use std::collections::HashMap;

use agent_framework_core::types::{
    Arguments, ChatResponse, ChatResponseJoiner, ChatResponseUpdate, Content, FunctionCall,
    MergeMode, Result,
};
use agent_framework_core::{BoxFuture, ChatStream, StreamWatch};
use serde_json::Value;

use super::read::identify_calls;
use crate::contents::{is_actionable, new_call_id, warn_empty_call_id};

/// Marks the calls in the updates and in the final answer. All fragments of one call get one id, and the final answer has the same.
pub(super) fn with_identity(reply: ChatStream) -> ChatStream {
    reply.watch(Marker::default())
}

#[derive(Default)]
struct Marker {
    calls: Vec<Known>,
    /// The latest call with a `call_id`.
    by_call: HashMap<String, usize>,
    last: Option<usize>,
    /// The answer from the marked updates. The client joins its own copies, which have no ids. With two calls under one `call_id`
    /// it cannot keep them apart.
    joiner: ChatResponseJoiner,
    /// A part got its id here, or another merge mode. When the client gave all ids itself, its own answer stays as it is.
    is_changed: bool,
    is_broken: bool,
}

/// What came of one call.
struct Known {
    id: String,
    call_id: String,
    /// The name, when a fragment had one.
    name: String,
    parts: usize,
    arguments: Text,
    /// A part with the name and without arguments came after the end of the arguments. It can be the start of a second call.
    is_named_again: bool,
}

/// What a part is for the call before it.
enum Part {
    /// It continues the call.
    Next,
    /// It says the complete call again.
    Repeated,
    /// It belongs to another call.
    Other,
}

impl StreamWatch<ChatResponseUpdate, ChatResponse> for Marker {
    fn update(
        &mut self,
        mut update: ChatResponseUpdate,
    ) -> BoxFuture<'_, Result<ChatResponseUpdate>> {
        for content in &mut update.contents {
            if is_actionable(content) {
                self.mark(content);
            }
        }
        if self.joiner.push(update.clone()).is_err() {
            self.is_broken = true;
        }
        Box::pin(std::future::ready(Ok(update)))
    }

    fn end(&mut self, end: Result<ChatResponse>) -> BoxFuture<'_, Result<ChatResponse>> {
        let joiner = std::mem::take(&mut self.joiner);
        let is_joined = self.is_changed && !self.is_broken;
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
    /// Finds the call that a part belongs to, or starts a new one. An id that the provider gave always stays.
    fn mark(&mut self, content: &mut Content) {
        let replaces = content.merge_mode == Some(MergeMode::Replace);
        let Some(call) = content.as_function_call_mut() else {
            return;
        };
        self.is_changed |= call.id.is_none();
        let before = self.before(call);
        let part = before
            .and_then(|index| self.calls.get(index))
            .map_or(Part::Other, |known| known.look_at(call, replaces));
        let index = match (before, &part) {
            (Some(index), Part::Next | Part::Repeated) => index,
            _ => self.start(call, before),
        };
        let Some(known) = self.calls.get_mut(index) else {
            return;
        };
        known.take(call, replaces || matches!(part, Part::Repeated));
        if !known.call_id.is_empty() {
            self.by_call.insert(known.call_id.clone(), index);
        }
        self.last = Some(index);
        if matches!(part, Part::Repeated) {
            // Without it, each reader that joins the parts would have the arguments two times.
            content.merge_mode = Some(MergeMode::Replace);
            self.is_changed = true;
        }
    }

    fn before(&self, call: &FunctionCall) -> Option<usize> {
        if call.call_id.is_empty() {
            // Only a fragment without any mark continues the call before it.
            return self.last.filter(|_| call.name.is_empty());
        }
        self.by_call.get(&call.call_id).copied()
    }

    fn start(&mut self, call: &mut FunctionCall, before: Option<usize>) -> usize {
        let before = before.and_then(|index| self.calls.get(index));
        if call.name.is_empty()
            && let Some(before) = before
        {
            // Its name came in a part of its own.
            call.name.clone_from(&before.name);
        }
        let id = call.id.clone().unwrap_or_else(new_call_id);
        let call_id = if call.id.is_some() {
            // It comes later, when the loop reads the complete answer.
            String::new()
        } else {
            if call.call_id.is_empty() {
                warn_empty_call_id();
            }
            id.clone()
        };
        self.calls.push(Known {
            id,
            call_id,
            name: String::new(),
            parts: 0,
            arguments: Text::default(),
            is_named_again: false,
        });
        self.calls.len() - 1
    }
}

impl Known {
    fn look_at(&self, call: &FunctionCall, replaces: bool) -> Part {
        let has_name = !call.name.is_empty();
        if let Some(id) = &call.id {
            let is_again = *id == self.id
                && self.arguments.is_complete()
                && matches!(&call.arguments, Some(Arguments::Text(text)) if self.arguments.is_equal(text));
            return if is_again { Part::Repeated } else { Part::Next };
        }
        if has_name && !self.name.is_empty() && self.name != call.name {
            return Part::Other;
        }
        if replaces {
            return Part::Next;
        }
        let text = match &call.arguments {
            // An object is always complete. So it starts a second call, unless the call before has only its name.
            Some(Arguments::Map(_)) if has_name && self.arguments.is_started() => {
                return Part::Other;
            }
            Some(Arguments::Text(text)) => text.as_str(),
            _ => return Part::Next,
        };
        if !self.arguments.is_complete() || !text.trim_start().starts_with(['{', '[']) {
            return Part::Next;
        }
        if has_name && self.parts > 1 && self.arguments.is_equal(text) {
            return Part::Repeated;
        }
        if has_name || self.is_named_again {
            Part::Other
        } else {
            Part::Next
        }
    }

    /// Gives the ids of the call to one of its parts, and remembers the part.
    fn take(&mut self, call: &mut FunctionCall, replaces: bool) {
        if let Some(id) = &call.id {
            self.id.clone_from(id);
        } else {
            call.id = Some(self.id.clone());
            if call.call_id.is_empty() {
                call.call_id.clone_from(&self.call_id);
            }
        }
        if !call.call_id.is_empty() {
            self.call_id.clone_from(&call.call_id);
        }
        if !call.name.is_empty() {
            self.name.clone_from(&call.name);
        }
        self.parts += 1;
        if replaces {
            self.arguments = Text::default();
            self.is_named_again = false;
        }
        match &call.arguments {
            Some(Arguments::Text(text)) if !text.trim().is_empty() => self.arguments.push(text),
            Some(Arguments::Map(_)) => self.arguments.end = End::Complete,
            _ => self.is_named_again |= self.arguments.is_complete() && !call.name.is_empty(),
        }
    }
}

/// The arguments so far. It reads each character once, so a long stream needs a time that grows with its length.
#[derive(Default)]
struct Text {
    text: String,
    depth: usize,
    is_in_text: bool,
    is_escaped: bool,
    end: End,
}

/// Whether the JSON object or list has its end.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum End {
    #[default]
    Open,
    Complete,
    /// More came behind the end. So the text is no JSON, and nobody has to read it again for each part.
    Passed,
}

impl Text {
    fn is_started(&self) -> bool {
        !self.text.is_empty() || self.is_complete()
    }

    fn is_complete(&self) -> bool {
        self.end != End::Open
    }

    fn push(&mut self, more: &str) {
        if self.is_complete() {
            self.end = End::Passed;
        }
        self.text.push_str(more);
        for byte in more.bytes() {
            if std::mem::take(&mut self.is_escaped) {
                continue;
            }
            match byte {
                b'\\' => self.is_escaped = self.is_in_text,
                b'"' => self.is_in_text = !self.is_in_text,
                _ if self.is_in_text => {}
                b'{' | b'[' => self.depth += 1,
                b'}' | b']' => {
                    self.depth = self.depth.saturating_sub(1);
                    if self.depth == 0 && self.end == End::Open {
                        self.end = End::Complete;
                    }
                }
                _ => {}
            }
        }
    }

    fn is_equal(&self, other: &str) -> bool {
        let read = |text: &str| serde_json::from_str::<Value>(text).ok();
        self.text == other
            || self.end != End::Passed
                && read(&self.text).is_some_and(|own| Some(own) == read(other))
    }
}

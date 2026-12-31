//! One message with calls, texts and results becomes several messages of the protocol.

use std::collections::HashSet;

use agent_framework_core::types::{Content, ContentKind, JsonMap, Message};
use serde_json::{Value, json};

use super::outbound::{Written, write_segment};
use crate::ids::new_id;

/// Splits a message that has results.
///
/// The protocol has one message per result, and a result must follow its call with nothing but other results between:
///
/// - The message with a call comes before the result of the call.
/// - Text before a result comes after it, when no call stands with the text.
/// - New calls wait while an older call still has no result.
/// - A result waits when its own call still waits.
///
/// `unanswered` has the calls of all messages before, so a call in one message and its result in the next stay together.
/// The first new message keeps the id. The others get new ids: an id with a number at its end could be the id of another
/// message.
pub(super) fn split<'a>(
    message: &'a Message,
    role: &'static str,
    unanswered: &mut HashSet<String>,
    written: &mut Written<'a>,
) {
    let mut splitter = Splitter {
        id: message.message_id.clone().filter(|id| !id.is_empty()),
        role,
        segment: Vec::new(),
        segment_calls: HashSet::new(),
        waiting: Vec::new(),
        unanswered,
        written,
    };
    for content in &message.contents {
        match &content.kind {
            ContentKind::FunctionResult(result) => splitter.result(content, &result.call_id),
            ContentKind::FunctionCall(call) => {
                splitter.segment_calls.insert(call.call_id.clone());
                splitter.segment.push(content);
            }
            ContentKind::Text(_) => splitter.segment.push(content),
            ContentKind::Data(_) | ContentKind::Uri(_) if role == "user" => {
                splitter.segment.push(content);
            }
            _ => {}
        }
    }
    splitter.flush();
    splitter.release();
}

struct Splitter<'a, 'w> {
    /// The id of the message, until the first new message takes it.
    id: Option<String>,
    role: &'static str,
    segment: Vec<&'a Content>,
    segment_calls: HashSet<String>,
    /// Results of calls that are in the segment.
    waiting: Vec<&'a Content>,
    unanswered: &'w mut HashSet<String>,
    written: &'w mut Written<'a>,
}

impl<'a> Splitter<'a, '_> {
    fn result(&mut self, content: &'a Content, call_id: &str) {
        if self.unanswered.contains(call_id) {
            self.write_result(content);
            if self.unanswered.is_empty() && !self.waiting.is_empty() {
                self.flush();
                self.release();
            }
        } else if !self.segment_calls.is_empty() && self.unanswered.is_empty() {
            self.flush();
            self.write_result(content);
            self.release();
        } else if self.segment_calls.contains(call_id) {
            self.waiting.push(content);
        } else {
            self.write_result(content);
        }
    }

    /// Writes the texts and calls that were held back.
    fn flush(&mut self) {
        let segment = std::mem::take(&mut self.segment);
        self.segment_calls.clear();
        let (content, calls) = write_segment(segment, self.role);
        if calls.is_empty() && content.as_str().is_some_and(str::is_empty) {
            return;
        }
        let mut message = JsonMap::from_iter([
            ("id".to_owned(), self.next_id().into()),
            ("role".to_owned(), self.role.into()),
            ("content".to_owned(), content),
        ]);
        if !calls.is_empty() {
            let ids = calls.iter().filter_map(|call| call.get("id")?.as_str());
            self.unanswered.extend(ids.map(str::to_owned));
            message.insert("tool_calls".to_owned(), calls.into());
        }
        self.written.messages.push(message);
    }

    /// Writes the results whose calls are written now.
    fn release(&mut self) {
        for content in std::mem::take(&mut self.waiting) {
            self.write_result(content);
        }
    }

    fn write_result(&mut self, content: &'a Content) {
        let Some(result) = content.as_function_result() else {
            return;
        };
        let message = json!({
            "id": self.next_id(),
            "role": "tool",
            "content": result.result.clone().unwrap_or_else(|| "".into()),
            "toolCallId": result.call_id,
        });
        if let Value::Object(message) = message {
            self.written
                .results
                .push((self.written.messages.len(), content));
            self.written.messages.push(message);
        }
        self.unanswered.remove(&result.call_id);
    }

    fn next_id(&mut self) -> String {
        self.id.take().unwrap_or_else(new_id)
    }
}

//! The messages of a run for the store and for the screen.

use std::collections::HashSet;

use agent_framework_core::types::{JsonMap, Result};
use serde_json::Value;

use super::EventWriter;
use super::flow::Segment;
use crate::messages::{CONFIRM, rename, screen_form, stored_form, within_limit};
use crate::protocol::{Event, EventKind};
use crate::snapshots::place_results;

impl EventWriter {
    /// The conversation after this run: `before`, and what came in this run in the order of the model.
    ///
    /// This is the form for the store.
    #[must_use]
    pub fn messages(&self, before: Vec<JsonMap>) -> Vec<JsonMap> {
        self.build(before, None)
    }

    /// The same without anything that can still change: no text, no reasoning, and only calls that have a result or that
    /// wait for a person. A run that stops here can go on later.
    #[must_use]
    pub fn safe_messages(&self, before: Vec<JsonMap>) -> Vec<JsonMap> {
        self.build(before, Some(&self.safe_calls()))
    }

    /// The event with all messages.
    ///
    /// # Errors
    ///
    /// A stored medium in `before` is broken.
    pub fn snapshot(&self, before: Vec<JsonMap>) -> Result<Event> {
        messages_event(self.messages(before))
    }

    fn build(&self, before: Vec<JsonMap>, safe: Option<&HashSet<usize>>) -> Vec<JsonMap> {
        let mut messages = before;
        let mut results: Vec<Vec<&JsonMap>> = Vec::new();
        results.resize_with(self.calls.all().len(), Vec::new);
        // Results for calls of an earlier run.
        let mut others = Vec::new();
        for result in &self.results {
            match result.call.and_then(|call| results.get_mut(call)) {
                Some(list) => list.push(&result.message),
                None => others.push(result.message.clone()),
            }
        }
        let others = place_results(&mut messages, others);
        for segment in self.segments.all() {
            match segment {
                Segment::Text(place) => {
                    let text = self.segments.text_at(*place);
                    let text = text.filter(|text| !text.text.is_empty() && safe.is_none());
                    messages.extend(
                        text.map(|text| assistant(&text.id, "content", text.text.as_str().into())),
                    );
                }
                Segment::Calls { id, calls } => {
                    let calls: Vec<usize> = calls
                        .iter()
                        .copied()
                        .filter(|call| safe.is_none_or(|safe| safe.contains(call)))
                        .collect();
                    if calls.is_empty() {
                        continue;
                    }
                    let shown: Vec<Value> = calls
                        .iter()
                        .filter_map(|call| self.calls.all().get(*call))
                        .map(super::flow::Call::to_json)
                        .collect();
                    messages.push(assistant(id, "tool_calls", shown.into()));
                    let answers = calls.iter().filter_map(|call| results.get(*call)).flatten();
                    messages.extend(answers.map(|answer| (*answer).clone()));
                }
                Segment::Reasoning(id) if safe.is_none() => {
                    messages.extend(self.reasoning.message(id));
                }
                Segment::Reasoning(_) | Segment::Results => {}
            }
        }
        messages.extend(others);
        within_limit(stored_form(messages), self.max_screen_bytes)
    }

    /// The calls whose arguments cannot change any more.
    fn safe_calls(&self) -> HashSet<usize> {
        let asked: HashSet<&str> = self
            .interrupts
            .iter()
            .filter_map(|interrupt| {
                let id = interrupt.get("toolCallId").or_else(|| interrupt.get("id"));
                id.and_then(Value::as_str)
            })
            .collect();
        let answered: HashSet<usize> = self.results.iter().filter_map(|it| it.call).collect();
        let is_safe = |(index, call): &(usize, &super::flow::Call)| {
            if answered.contains(index) || asked.contains(call.id.as_str()) {
                return true;
            }
            // The question goes with the call that it asks about.
            call.name == CONFIRM
                && serde_json::from_str::<JsonMap>(&call.arguments).is_ok_and(|arguments| {
                    let about = arguments.get("function_call_id").and_then(Value::as_str);
                    about.is_none_or(|id| asked.contains(id))
                })
        };
        self.calls
            .all()
            .iter()
            .enumerate()
            .filter(is_safe)
            .map(|(index, _)| index)
            .collect()
    }
}

fn assistant(id: &str, name: &str, value: Value) -> JsonMap {
    JsonMap::from_iter([
        ("id".to_owned(), id.into()),
        ("role".to_owned(), "assistant".into()),
        (name.to_owned(), value),
    ])
}

/// The event for messages from the store: the texts for the screen, and the names of the protocol.
pub(crate) fn messages_event(messages: Vec<JsonMap>) -> Result<Event> {
    let mut messages = screen_form(messages)?;
    for message in &mut messages {
        rename(message, "tool_calls", "toolCalls");
        rename(message, "tool_call_id", "toolCallId");
        rename(message, "encrypted_value", "encryptedValue");
    }
    Ok(EventKind::MessagesSnapshot { messages }.into())
}

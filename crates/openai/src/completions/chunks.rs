//! Reads the pieces of a streamed answer.

use std::collections::HashMap;
use std::sync::Arc;

use agent_framework_core::types::{
    ChatResponse, ChatResponseJoiner, ChatResponseUpdate, Content, ContentKind, Error,
    FinishReason, MergeMode, Raw, Result, Role,
};
use agent_framework_core::{confirm_end, is_local_call};
use http::HeaderMap;
use serde_json::Value;

use super::answer::Body;
use super::choice::{contents, finish_reason, properties};
use super::unknown::UnknownCalls;
use super::{CompletionDialect, usage};
use crate::request::calls::json_text;
use crate::response::errors::{body_value, error_of, failed, read_error};
use crate::response::json::{Fields, RawJson, is_said};
use crate::response::stream::{End, ReadEvents};
use crate::response::{AnswerFacts, Interrupted};

/// Reads the pieces of one answer in their order. It keeps nothing for another answer.
pub(super) struct Chunks {
    dialect: Arc<dyn CompletionDialect>,
    /// They go out with the first update.
    headers: Option<HeaderMap>,
    /// The model of the request, until the service names the one that it used.
    model: Option<String>,
    id: Option<String>,
    /// The calls by the number of their choice and their own number.
    calls: HashMap<(i64, i64), KnownCall>,
    /// How each choice ended, by its number.
    ends: HashMap<i64, ChoiceEnd>,
    joiner: ChatResponseJoiner,
    details: Details,
    unknown: UnknownCalls,
    events: usize,
    end: End,
}

#[derive(Default)]
struct ChoiceEnd {
    /// The choice has a call for this program.
    has_call: bool,
    reason: Option<FinishReason>,
}

struct KnownCall {
    /// The id of the framework. The service can use its own id for two calls.
    id: String,
    call_id: String,
}

/// The pieces of the reasoning that only the service can read. All of them must go back, and the joiner keeps only the last one.
#[derive(Default)]
struct Details {
    all: Vec<Value>,
    last: Option<String>,
}

impl Chunks {
    pub(super) fn new(
        dialect: Arc<dyn CompletionDialect>,
        headers: HeaderMap,
        model: Option<String>,
    ) -> Self {
        Self {
            dialect,
            headers: Some(headers),
            model,
            id: None,
            calls: HashMap::new(),
            ends: HashMap::new(),
            joiner: ChatResponseJoiner::new(),
            details: Details::default(),
            unknown: UnknownCalls::default(),
            events: 0,
            end: End::Open,
        }
    }

    fn update(&mut self, body: &Body, json: RawJson) -> Result<Option<ChatResponseUpdate>> {
        if let Some(error) = body.error.as_ref().filter(|error| is_said(error)) {
            return Err(failed(error_of(error)));
        }
        self.events += 1;
        // One answer has one id. Some services send another one in each piece, and each would start a new message.
        if self.id.is_none() {
            self.id = body.id().map(str::to_owned);
        }
        if let Some(model) = body.model() {
            self.model = Some(model.to_owned());
        }
        let choices = body.choices.as_deref().unwrap_or_default();
        let counts = body.usage.as_ref().filter(|usage| is_said(usage));
        if choices.is_empty() && counts.is_none() {
            return Ok(None);
        }
        let mut update = ChatResponseUpdate {
            role: Some(Role::ASSISTANT),
            response_id: self.id.clone(),
            message_id: self.id.clone(),
            created_at: body.created_at(),
            model: self.model.clone(),
            raw: Raw::new(json),
            ..ChatResponseUpdate::default()
        };
        if let Some(headers) = self.headers.take() {
            update.raw.append(Raw::new(AnswerFacts::with(headers)));
        }
        // The service counts the whole answer so far, so this is the total and not one more part of it.
        let counts = counts.and_then(usage::read).map(Content::usage);
        let counts = counts.map(|counts| counts.with_merge_mode(MergeMode::Replace));
        update.contents.extend(counts);
        let mut logprobs = None;
        for choice in choices {
            // A piece without probabilities does not remove the last ones.
            logprobs = choice.field("logprobs").or(logprobs);
            let number = choice.number("index").unwrap_or_default();
            let end = self.ends.entry(number).or_default();
            // Azure sends `null` here at the end, or nothing at all.
            if let Some(delta) = choice.field("delta") {
                self.details.add(delta);
                self.unknown.add(number, delta);
                let mut contents = contents(delta, Some(number), self.dialect.as_ref())?;
                end.has_call |= contents.iter().any(is_local_call);
                for content in &mut contents {
                    self.name_call(content);
                }
                update.contents.append(&mut contents);
            }
            if let Some(reason) = finish_reason(choice) {
                self.ends.entry(number).or_default().reason = Some(reason.clone());
                update.finish_reason = Some(reason);
                update.contents.append(&mut self.unknown.take(number));
            }
        }
        // The body may end when each choice that started has its end.
        let mut ends = self.ends.values();
        if self.end != End::Reached && !self.ends.is_empty() {
            self.end = if ends.all(|end| end.reason.is_some()) {
                End::Known
            } else {
                End::Open
            };
        }
        let properties = properties(body.system_fingerprint.as_deref(), logprobs);
        update.additional_properties = Some(properties).filter(|all| !all.is_empty());
        self.joiner.push(update.clone())?;
        Ok(Some(update))
    }

    /// Gives each piece of a call the ids of the call. The service sends its id only with the first piece.
    fn name_call(&mut self, content: &mut Content) {
        let properties = &content.additional_properties;
        let number = |key| properties.get(key)?.as_i64();
        let place = number("tool_call_choice_index").zip(number("tool_call_index"));
        let (Some(place), ContentKind::FunctionCall(call)) = (place, &mut content.kind) else {
            return;
        };
        let known = self.calls.get(&place).filter(|known| {
            // Some services give each call the number 0. A name and another id say that a new call starts.
            let is_new = !known.call_id.is_empty() && !call.call_id.is_empty();
            !is_new || call.call_id == known.call_id || call.name.is_empty()
        });
        let known = match known {
            Some(known) => KnownCall {
                id: known.id.clone(),
                call_id: if known.call_id.is_empty() {
                    call.call_id.clone()
                } else {
                    known.call_id.clone()
                },
            },
            None => KnownCall {
                id: format!("af-call-{}", uuid::Uuid::new_v4().simple()),
                call_id: call.call_id.clone(),
            },
        };
        call.id = Some(known.id.clone());
        call.call_id.clone_from(&known.call_id);
        self.calls.insert(place, known);
    }
}

impl ReadEvents for Chunks {
    type Update = ChatResponseUpdate;
    type Answer = ChatResponse;

    fn read(&mut self, json: &RawJson, name: &str) -> Result<Option<ChatResponseUpdate>> {
        if name == "error" {
            let body = body_value(json.as_bytes());
            return Err(failed(read_error(&body)));
        }
        let read = |json: &RawJson| Ok((json.parse::<Body>()?, json.clone()));
        let (body, json) = json.tolerant(read)?;
        self.update(&body, json)
    }

    fn done(&mut self) {
        self.end = End::Reached;
    }

    fn end(&self) -> End {
        self.end
    }

    fn interrupted(&self) -> Interrupted {
        Interrupted {
            response_id: self.id.clone(),
            events: self.events,
        }
    }

    fn finish(mut self) -> Result<ChatResponse> {
        // Each choice has its own end. Without a reason for it, only the mark after the last event says that nothing is cut.
        let is_complete = self.end == End::Reached;
        for end in self.ends.values().filter(|end| end.has_call) {
            confirm_end(end.reason.as_ref(), is_complete)?;
        }
        let late = self.unknown.take_all();
        if !late.is_empty() {
            self.joiner.push(ChatResponseUpdate {
                role: Some(Role::ASSISTANT),
                contents: late,
                response_id: self.id.clone(),
                message_id: self.id.clone(),
                ..ChatResponseUpdate::default()
            })?;
        }
        let mut response = self.joiner.finish()?;
        let messages = response.messages.iter_mut();
        self.details.write(messages.flat_map(|it| &mut it.contents));
        if response.model.is_none() {
            response.model = self.model;
        }
        Ok(response)
    }

    fn explain(&self, error: Error) -> Error {
        self.dialect.explain(error)
    }
}

impl Details {
    fn add(&mut self, delta: &Value) {
        let Some(details) = delta.field("reasoning_details") else {
            return;
        };
        if let Value::Array(pieces) = details {
            self.all.extend_from_slice(pieces);
            self.last = Some(json_text(details));
        }
    }

    /// Puts all pieces where the last one is. A dialect can use this field for something else, and then nothing changes.
    fn write<'a>(self, contents: impl Iterator<Item = &'a mut Content>) {
        for content in contents {
            if let ContentKind::Reasoning(reasoning) = &mut content.kind
                && reasoning.protected_data.is_some()
                && reasoning.protected_data == self.last
            {
                reasoning.protected_data = Some(json_text(&Value::Array(self.all)));
                return;
            }
        }
    }
}

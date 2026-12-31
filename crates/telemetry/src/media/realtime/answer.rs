//! The answers of a live session that are open now.

use std::collections::VecDeque;
use std::sync::Arc;

use agent_framework_core::telemetry::metrics::TIME_TO_FIRST_CHUNK;
use agent_framework_core::telemetry::names;
use agent_framework_core::types::{Content, Error};
use agent_framework_media::realtime::{
    Answered, RealtimeSession, ResponseStatus, Said, ServerBody, ServerMessage,
    ServerMessageKind as Kind,
};
use serde_json::Value;

use super::{Facts, words};
use crate::media::names::{RECEIVED_MODALITIES, RESPONSE_OPTIONS};
use crate::media::open_options;
use crate::operation::{Operation, seconds_since};

/// The most messages without an answer that are kept. A session that only writes down speech never has an answer.
const MOST_LOOSE: usize = 64;

/// Reads the messages of the service. An answer starts with its first message, and its span ends with `response_done`.
pub(super) struct Answers {
    facts: Facts,
    session: Arc<dyn RealtimeSession>,
    /// A service can make several answers at the same time.
    open: Vec<Answer>,
    /// What the person said and what went wrong. It goes to the next answer that ends.
    loose: VecDeque<Value>,
}

impl Answers {
    pub(super) const fn new(facts: Facts, session: Arc<dyn RealtimeSession>) -> Self {
        Self {
            facts,
            session,
            open: Vec::new(),
            loose: VecDeque::new(),
        }
    }

    pub(super) fn see(&mut self, message: &ServerMessage) {
        match &message.body {
            ServerBody::Said(said) => {
                let answer = self.answer(said.response_id.as_deref());
                answer.said(&message.kind, said);
            }
            ServerBody::Item(item) if message.kind == Kind::RESPONSE_ITEM_DONE => {
                let answer = self.answer(item.response_id.as_deref());
                answer.received("item");
                if let Some(item) = item
                    .item
                    .as_ref()
                    .filter(|_| answer.operation.shows_content())
                {
                    let is_said = answer.is_said;
                    answer.messages.extend(words::item(item, is_said));
                }
            }
            ServerBody::Response(response) if message.kind == Kind::RESPONSE_DONE => {
                self.answer(response.response_id.as_deref());
                if let Some(answer) = self.take(response.response_id.as_deref()) {
                    answer.done(response, self.loose.drain(..));
                }
            }
            ServerBody::Response(response) => {
                self.answer(response.response_id.as_deref());
            }
            ServerBody::Heard(heard) if message.kind == Kind::INPUT_TRANSCRIPTION_COMPLETED => {
                let text = heard.text.as_deref();
                self.keep("user", "input_transcription", text);
            }
            ServerBody::Problem(problem) => {
                let text = message_of(problem.error.as_ref());
                self.keep("system", "error", text);
            }
            _ if message.kind == Kind::RESPONSE_CREATED => {
                self.answer(None);
            }
            _ => {}
        }
    }

    /// The session broke. Without an open answer there is still a span that says so.
    pub(super) fn fail(&mut self, error: &Error) {
        if self.open.is_empty() {
            self.answer(None);
        }
        for mut answer in self.open.drain(..) {
            answer.messages.splice(0..0, self.loose.drain(..));
            answer.operation.failed(error);
        }
    }

    /// The place of the answer with this id. A message without an id belongs to the newest answer, and an answer without an id is
    /// every one.
    fn place(&self, id: Option<&str>) -> Option<usize> {
        let is_same = |answer: &Answer| match (id, answer.id.as_deref()) {
            (Some(id), Some(known)) => id == known,
            _ => true,
        };
        self.open.iter().rposition(is_same)
    }

    fn take(&mut self, id: Option<&str>) -> Option<Answer> {
        let place = self.place(id)?;
        Some(self.open.remove(place))
    }

    /// The answer with this id. It begins now when it is new.
    fn answer(&mut self, id: Option<&str>) -> &mut Answer {
        let mut answer = self.take(id).unwrap_or_else(|| {
            let options = self.session.options();
            Answer::new(self.facts.operation(options.as_deref()))
        });
        if answer.id.is_none() {
            answer.id = id.map(str::to_owned);
        }
        self.open.push_mut(answer)
    }

    fn keep(&mut self, role: &str, kind: &str, text: Option<&str>) {
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            return;
        };
        if !self.facts.telemetry.shows_content() {
            return;
        }
        if self.loose.len() == MOST_LOOSE {
            self.loose.pop_front();
        }
        self.loose.push_back(words::short(role, kind, text));
    }
}

/// One answer that is not over.
struct Answer {
    id: Option<String>,
    operation: Operation,
    /// The kinds of what came, each one time, in the order in which they came.
    modalities: Vec<&'static str>,
    messages: Vec<Value>,
    /// The words of the message that comes now, and its kind.
    now: Option<(&'static str, String)>,
    /// The words came already. An item repeats them.
    is_said: bool,
    /// Sound comes now, and a message says so.
    is_sounding: bool,
}

impl Answer {
    fn new(operation: Operation) -> Self {
        Self {
            id: None,
            operation,
            modalities: Vec::new(),
            messages: Vec::new(),
            now: None,
            is_said: false,
            is_sounding: false,
        }
    }

    fn received(&mut self, modality: &'static str) {
        if self.modalities.is_empty() {
            let seconds = seconds_since(self.operation.began());
            let span = self.operation.span();
            span.record(names::TIME_TO_FIRST_CHUNK, seconds);
            self.operation.measure(&TIME_TO_FIRST_CHUNK, seconds, None);
        }
        if !self.modalities.contains(&modality) {
            self.modalities.push(modality);
        }
    }

    fn said(&mut self, kind: &Kind, said: &Said) {
        let is_end = [
            Kind::OUTPUT_TEXT_DONE,
            Kind::OUTPUT_TRANSCRIPTION_DONE,
            Kind::OUTPUT_AUDIO_DONE,
        ]
        .contains(kind);
        let (modality, part) = if [Kind::OUTPUT_TEXT_DELTA, Kind::OUTPUT_TEXT_DONE].contains(kind) {
            ("text", "text")
        } else if [Kind::OUTPUT_AUDIO_DELTA, Kind::OUTPUT_AUDIO_DONE].contains(kind) {
            ("audio", "audio")
        } else {
            ("transcription", "output_transcription")
        };
        self.received(modality);
        if !self.operation.shows_content() {
            return;
        }
        if modality == "audio" {
            // The sound itself is too long for a span.
            if !std::mem::replace(&mut self.is_sounding, !is_end) {
                self.messages
                    .push(words::short("assistant", part, "[audio data]"));
            }
            return;
        }
        let text = said.text.as_deref().unwrap_or_default();
        if self.now.as_ref().is_some_and(|(now, _)| *now != part) {
            self.flush();
        }
        let (_, now) = self.now.get_or_insert((part, String::new()));
        if !is_end {
            now.push_str(text);
            return;
        }
        // The end of a message repeats all of its words.
        if !text.is_empty() {
            text.clone_into(now);
        }
        self.flush();
    }

    /// The message that comes now is over, or something else begins.
    fn flush(&mut self) {
        if let Some((kind, text)) = self.now.take().filter(|(_, text)| !text.is_empty()) {
            self.is_said = true;
            self.messages.push(words::short("assistant", kind, &text));
        }
    }

    fn done(mut self, response: &Answered, loose: impl Iterator<Item = Value>) {
        self.operation.stop_clock();
        self.flush();
        self.messages.splice(0..0, loose);
        let status = response.status.as_ref().map(ResponseStatus::as_str);
        let id = response.response_id.as_deref();
        self.operation.answered(id, None, status);
        if let Some(usage) = &response.usage_details {
            self.operation.used(usage);
        }
        if self.operation.shows_content()
            && let Some(metadata) = open_options(&response.metadata)
        {
            // Safe in a span: `metadata` is here only when the switch for private data is on.
            self.operation.span().record(RESPONSE_OPTIONS, metadata);
        }
        if let Some(error) = &response.error {
            let code = error.as_error().and_then(|error| error.error_code.clone());
            let code = code.unwrap_or_else(|| "RealtimeError".to_owned());
            let text = message_of(Some(error)).unwrap_or_default();
            self.operation.failed_as(code, text);
        }
    }
}

/// Every way out tells what came: the end, an error, or a reader that left.
impl Drop for Answer {
    fn drop(&mut self) {
        self.flush();
        let span = self.operation.span();
        if !self.modalities.is_empty() {
            let modalities = Value::from(std::mem::take(&mut self.modalities));
            // Safe in a span: `modalities` are words of the protocol.
            span.record(RECEIVED_MODALITIES, modalities.to_string());
        }
        if !self.messages.is_empty() {
            let messages = Value::from(std::mem::take(&mut self.messages));
            // Safe in a span: `messages` is here only when the switch for private data is on.
            span.record(names::OUTPUT_MESSAGES, messages.to_string());
        }
    }
}

fn message_of(error: Option<&Content>) -> Option<&str> {
    error?.as_error()?.message.as_deref()
}

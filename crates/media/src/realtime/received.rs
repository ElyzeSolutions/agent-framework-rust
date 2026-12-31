//! What a live session tells the program.

use std::borrow::Cow;
use std::fmt;

use agent_framework_core::types::{Content, JsonMap, Raw, UsageDetails};

use super::{AudioFormat, RealtimeItem};

/// What a message of the service is about. A provider can have a kind that this version does not know.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ServerMessageKind(Cow<'static, str>);

impl ServerMessageKind {
    /// Only [`ServerMessage::raw`] says something.
    pub const RAW: Self = Self(Cow::Borrowed("raw"));
    /// The next part of what the person said.
    pub const INPUT_TRANSCRIPTION_DELTA: Self = Self(Cow::Borrowed("input_transcription_delta"));
    /// All that the person said in this turn.
    pub const INPUT_TRANSCRIPTION_COMPLETED: Self =
        Self(Cow::Borrowed("input_transcription_completed"));
    /// The service could not write down what the person said.
    pub const INPUT_TRANSCRIPTION_FAILED: Self = Self(Cow::Borrowed("input_transcription_failed"));
    /// The person begins to speak. A program that plays the voice of the model stops it now.
    pub const INPUT_SPEECH_STARTED: Self = Self(Cow::Borrowed("input_speech_started"));
    /// The person stops to speak.
    pub const INPUT_SPEECH_STOPPED: Self = Self(Cow::Borrowed("input_speech_stopped"));
    /// The next part of a written answer.
    pub const OUTPUT_TEXT_DELTA: Self = Self(Cow::Borrowed("output_text_delta"));
    /// The whole written answer.
    pub const OUTPUT_TEXT_DONE: Self = Self(Cow::Borrowed("output_text_done"));
    /// The next part of the sound of the model.
    pub const OUTPUT_AUDIO_DELTA: Self = Self(Cow::Borrowed("output_audio_delta"));
    /// The sound of the model is complete.
    pub const OUTPUT_AUDIO_DONE: Self = Self(Cow::Borrowed("output_audio_done"));
    /// The next words that the model says in its sound.
    pub const OUTPUT_TRANSCRIPTION_DELTA: Self = Self(Cow::Borrowed("output_transcription_delta"));
    /// All words that the model said in its sound.
    pub const OUTPUT_TRANSCRIPTION_DONE: Self = Self(Cow::Borrowed("output_transcription_done"));
    /// The model begins an answer.
    pub const RESPONSE_CREATED: Self = Self(Cow::Borrowed("response_created"));
    /// The answer is over. [`Answered::status`] says how.
    pub const RESPONSE_DONE: Self = Self(Cow::Borrowed("response_done"));
    /// The answer got a new item.
    pub const RESPONSE_ITEM_ADDED: Self = Self(Cow::Borrowed("response_item_added"));
    /// An item of the answer is complete, for example a call of a tool.
    pub const RESPONSE_ITEM_DONE: Self = Self(Cow::Borrowed("response_item_done"));
    /// The conversation got a new item.
    pub const ITEM_ADDED: Self = Self(Cow::Borrowed("item_added"));
    /// An item of the conversation is complete.
    pub const ITEM_DONE: Self = Self(Cow::Borrowed("item_done"));
    /// Something went wrong. Most sessions go on.
    pub const ERROR: Self = Self(Cow::Borrowed("error"));

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&'static str> for ServerMessageKind {
    fn from(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }
}

impl From<String> for ServerMessageKind {
    fn from(name: String) -> Self {
        Self(Cow::Owned(name))
    }
}

impl Default for ServerMessageKind {
    fn default() -> Self {
        Self::RAW
    }
}

impl fmt::Display for ServerMessageKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// How an answer ended. A provider can have a status that this version does not know.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResponseStatus(Cow<'static, str>);

impl ResponseStatus {
    /// The answer is complete.
    pub const COMPLETED: Self = Self(Cow::Borrowed("completed"));
    /// Somebody stopped the answer, for example the person who began to speak.
    pub const CANCELLED: Self = Self(Cow::Borrowed("cancelled"));
    /// The answer was cut, for example at the most tokens.
    pub const INCOMPLETE: Self = Self(Cow::Borrowed("incomplete"));
    /// The model failed.
    pub const FAILED: Self = Self(Cow::Borrowed("failed"));

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&'static str> for ResponseStatus {
    fn from(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }
}

impl From<String> for ResponseStatus {
    fn from(name: String) -> Self {
        Self(Cow::Owned(name))
    }
}

/// One message of the service.
#[derive(Debug, Clone, Default)]
pub struct ServerMessage {
    /// The id of the message.
    pub id: Option<String>,
    /// What it is about.
    pub kind: ServerMessageKind,
    /// What it says.
    pub body: ServerBody,
    /// What the provider gave.
    pub raw: Raw,
}

impl ServerMessage {
    /// A message of this kind.
    pub fn new(kind: impl Into<ServerMessageKind>, body: ServerBody) -> Self {
        Self {
            kind: kind.into(),
            body,
            ..Self::default()
        }
    }

    /// Sets the id.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }
}

/// What a message says.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub enum ServerBody {
    /// Only the raw value says something.
    #[default]
    Raw,
    /// Something went wrong.
    Problem(Problem),
    /// The person said something, or begins or stops to speak.
    Heard(Heard),
    /// The model says something.
    Said(Said),
    /// An answer begins or ends.
    Response(Box<Answered>),
    /// An item of an answer or of the conversation.
    Item(AnsweredItem),
}

/// Something went wrong.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Problem {
    /// What went wrong, as an error content.
    pub error: Option<Content>,
    /// The id of the message of the program that caused it.
    pub cause_id: Option<String>,
}

/// What the person said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Heard {
    /// The item of the conversation.
    pub item_id: Option<String>,
    /// The number of the content in the item.
    pub content_index: Option<u32>,
    /// The words.
    pub text: Option<String>,
    /// The token counts of the model that writes.
    pub usage_details: Option<UsageDetails>,
    /// Why there are no words, as an error content.
    pub error: Option<Content>,
}

/// What the model says: words or sound.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    /// The answer.
    pub response_id: Option<String>,
    /// The item of the answer.
    pub item_id: Option<String>,
    /// The number of the item in the answer.
    pub output_index: Option<u32>,
    /// The number of the content in the item.
    pub content_index: Option<u32>,
    /// The words.
    pub text: Option<String>,
    /// The sound, with its media type.
    pub audio: Option<Content>,
}

/// An answer of the model as a whole.
#[derive(Debug, Clone, Default)]
pub struct Answered {
    /// The answer.
    pub response_id: Option<String>,
    /// How it ended.
    pub status: Option<ResponseStatus>,
    /// Why it failed, as an error content.
    pub error: Option<Content>,
    /// Its items.
    pub items: Vec<RealtimeItem>,
    /// The token counts.
    pub usage_details: Option<UsageDetails>,
    /// The format of the sound.
    pub output_format: Option<AudioFormat>,
    /// The voice.
    pub voice: Option<String>,
    /// What the model gives.
    pub output_modalities: Vec<String>,
    /// The most tokens. `None` is no limit.
    pub max_output_tokens: Option<u32>,
    /// The values that the program sent with its request.
    pub metadata: JsonMap,
}

/// An item of an answer or of the conversation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnsweredItem {
    /// The answer.
    pub response_id: Option<String>,
    /// The number of the item in the answer.
    pub output_index: Option<u32>,
    /// The item.
    pub item: Option<RealtimeItem>,
}

//! The options of a live session and of one answer in it.

use std::borrow::Cow;
use std::fmt;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolChoice};

use super::{AudioFormat, RealtimeItem};
use crate::names::Names;

/// What a session is for. A provider can have a kind that this version does not know.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionKind(Cow<'static, str>);

impl SessionKind {
    /// The model answers.
    pub const CONVERSATION: Self = Self(Cow::Borrowed("conversation"));
    /// The service only writes down what the person says.
    pub const TRANSCRIPTION: Self = Self(Cow::Borrowed("transcription"));

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for SessionKind {
    fn default() -> Self {
        Self::CONVERSATION
    }
}

impl From<String> for SessionKind {
    fn from(name: String) -> Self {
        Self(Cow::Owned(name))
    }
}

/// The options of a session. A value that is not set stays as it is at the service.
#[derive(Clone, Default)]
pub struct RealtimeOptions {
    /// What the session is for.
    pub kind: SessionKind,
    /// The model.
    pub model: Option<String>,
    /// The system text.
    pub instructions: Option<String>,
    /// The format of the sound that the program sends.
    pub input_format: Option<AudioFormat>,
    /// The format of the sound that the model sends.
    pub output_format: Option<AudioFormat>,
    /// How the service writes down what the person says. Without it, the program gets no text of the person.
    pub transcription: Option<TranscriptionOptions>,
    /// How the service finds out that the person speaks.
    pub voice_detection: Option<VoiceDetection>,
    /// The voice of the model.
    pub voice: Option<String>,
    /// What the model gives, for example `text` or `audio`. Empty means that it is not set.
    pub output_modalities: Vec<String>,
    /// The most tokens of an answer.
    pub max_output_tokens: Option<u32>,
    /// Whether the model must use a tool.
    pub tool_choice: Option<ToolChoice>,
    /// The tools. An empty list takes all of them away.
    pub tools: Option<Vec<Tool>>,
    /// Options of one service. They go into its JSON and win over the other options. An object joins the one with the same name.
    pub extra: JsonMap,
}

impl RealtimeOptions {
    /// Changes the options as a session does it: a value that is not set in `later` stays as it is.
    pub fn update(&mut self, later: &Self) {
        fn set<T: Clone>(value: &mut Option<T>, later: Option<&T>) {
            if let Some(later) = later {
                *value = Some(later.clone());
            }
        }
        self.kind.clone_from(&later.kind);
        set(&mut self.model, later.model.as_ref());
        set(&mut self.instructions, later.instructions.as_ref());
        set(&mut self.input_format, later.input_format.as_ref());
        set(&mut self.output_format, later.output_format.as_ref());
        set(&mut self.transcription, later.transcription.as_ref());
        set(&mut self.voice_detection, later.voice_detection.as_ref());
        set(&mut self.voice, later.voice.as_ref());
        set(
            &mut self.max_output_tokens,
            later.max_output_tokens.as_ref(),
        );
        set(&mut self.tool_choice, later.tool_choice.as_ref());
        set(&mut self.tools, later.tools.as_ref());
        if !later.output_modalities.is_empty() {
            self.output_modalities.clone_from(&later.output_modalities);
        }
        for (name, value) in &later.extra {
            self.extra.insert(name.clone(), value.clone());
        }
    }
}

/// An open option can hold a credential, so only the names are shown.
impl fmt::Debug for RealtimeOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealtimeOptions")
            .field("kind", &self.kind)
            .field("model", &self.model)
            .field("instructions", &self.instructions)
            .field("input_format", &self.input_format)
            .field("output_format", &self.output_format)
            .field("transcription", &self.transcription)
            .field("voice_detection", &self.voice_detection)
            .field("voice", &self.voice)
            .field("output_modalities", &self.output_modalities)
            .field("max_output_tokens", &self.max_output_tokens)
            .field("tool_choice", &self.tool_choice)
            .field("tools", &self.tools)
            .field("extra", &Names(&self.extra))
            .finish()
    }
}

/// How a service writes down what the person says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TranscriptionOptions {
    /// The model that writes.
    pub model: Option<String>,
    /// The language of the person, for example `de`.
    pub language: Option<String>,
    /// Names and words that can come.
    pub prompt: Option<String>,
}

/// How the service finds out when the person begins and ends to speak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceDetection {
    /// The service decides when the turn of the person ends. Without it, the program says so with [`ClientAction::CommitAudio`]
    /// and [`ClientAction::Respond`].
    ///
    /// [`ClientAction::CommitAudio`]: super::ClientAction::CommitAudio
    /// [`ClientAction::Respond`]: super::ClientAction::Respond
    pub is_enabled: bool,
    /// The model stops to speak when the person begins.
    pub allows_interruption: bool,
}

impl Default for VoiceDetection {
    fn default() -> Self {
        Self {
            is_enabled: true,
            allows_interruption: true,
        }
    }
}

/// The options of one answer. A value that is not set is the one of the session.
#[derive(Clone, Default)]
pub struct RealtimeResponseOptions {
    /// The model reads these items and not the conversation.
    pub items: Option<Vec<RealtimeItem>>,
    /// The system text.
    pub instructions: Option<String>,
    /// The format of the sound.
    pub output_format: Option<AudioFormat>,
    /// The voice.
    pub voice: Option<String>,
    /// The answer does not become a part of the conversation.
    pub is_outside_conversation: Option<bool>,
    /// The most tokens.
    pub max_output_tokens: Option<u32>,
    /// What the model gives, for example `text` or `audio`. Empty means that it is not set.
    pub output_modalities: Vec<String>,
    /// Whether the model must use a tool.
    pub tool_choice: Option<ToolChoice>,
    /// The tools.
    pub tools: Option<Vec<Tool>>,
    /// Values of the program. The service gives them back with the answer.
    pub metadata: JsonMap,
    /// Options of one service. They go into its JSON and win over the other options. An object joins the one with the same name.
    pub extra: JsonMap,
}

/// Open values can be private, so only the names are shown.
impl fmt::Debug for RealtimeResponseOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealtimeResponseOptions")
            .field("items", &self.items)
            .field("instructions", &self.instructions)
            .field("output_format", &self.output_format)
            .field("voice", &self.voice)
            .field("is_outside_conversation", &self.is_outside_conversation)
            .field("max_output_tokens", &self.max_output_tokens)
            .field("output_modalities", &self.output_modalities)
            .field("tool_choice", &self.tool_choice)
            .field("tools", &self.tools)
            .field("metadata", &Names(&self.metadata))
            .field("extra", &Names(&self.extra))
            .finish()
    }
}

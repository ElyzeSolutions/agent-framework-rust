//! Text becomes speech.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Content, JsonMap, Raw, Result, UsageDetails};
use agent_framework_core::{Delivery, ModelCallInfo, ResponseStream};
use serde::{Deserialize, Serialize};

use super::SpeechUpdateKind;
use super::join::{joined, with_usage};
use crate::ServiceInfo;
use crate::names::Names;

/// The parts of a sound, and the whole sound at the end.
pub type TextToSpeechStream = ResponseStream<TextToSpeechUpdate, TextToSpeechResponse>;

/// Reads a text aloud.
pub trait TextToSpeechClient: Send + Sync {
    /// The service behind this client.
    fn info(&self) -> &ServiceInfo;

    /// Sends one request. Nothing is sent before the first read of the stream, and a dropped stream stops the request.
    ///
    /// A caller that wants only the whole sound calls [`ResponseStream::finish`].
    fn speak(&self, request: TextToSpeechRequest) -> TextToSpeechStream;
}

#[deny(clippy::missing_trait_methods)]
impl<T: TextToSpeechClient + ?Sized> TextToSpeechClient for Arc<T> {
    fn info(&self) -> &ServiceInfo {
        (**self).info()
    }

    fn speak(&self, request: TextToSpeechRequest) -> TextToSpeechStream {
        (**self).speak(request)
    }
}

/// One request.
#[derive(Debug, Clone, Default)]
pub struct TextToSpeechRequest {
    /// The text to read aloud.
    pub text: String,
    /// The options.
    pub options: TextToSpeechOptions,
    /// How the service sends its answer.
    pub delivery: Delivery,
    /// The run that this request belongs to, with its values, for example headers.
    pub call: ModelCallInfo,
}

impl TextToSpeechRequest {
    /// Asks for the sound of this text.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Sets the options.
    #[must_use]
    pub fn with_options(mut self, options: TextToSpeechOptions) -> Self {
        self.options = options;
        self
    }

    /// Chooses how the service sends its answer.
    #[must_use]
    pub fn with_delivery(mut self, delivery: Delivery) -> Self {
        self.delivery = delivery;
        self
    }
}

/// The options of a request. A value that is not set is up to the service.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextToSpeechOptions {
    /// The model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The voice, by its name at the service.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// The language, for example `de`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The format of the sound, for example `mp3`, or a media type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_format: Option<String>,
    /// How fast the voice speaks. 1 is normal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// How high the voice is. 1 is normal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch: Option<f64>,
    /// How loud the voice is, from 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    /// Options of one service. They go into the request as they are.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// An open option can hold a header with a credential, so only the names are shown.
impl fmt::Debug for TextToSpeechOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            model,
            voice,
            language,
            audio_format,
            speed,
            pitch,
            volume,
            extra,
        } = self;
        f.debug_struct("TextToSpeechOptions")
            .field("model", model)
            .field("voice", voice)
            .field("language", language)
            .field("audio_format", audio_format)
            .field("speed", speed)
            .field("pitch", pitch)
            .field("volume", volume)
            .field("extra", &Names(extra))
            .finish()
    }
}

/// The whole sound of a text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextToSpeechResponse {
    /// The sound. A sound that came as a stream has one `data` part for each part of the stream.
    pub contents: Vec<Content>,
    /// The id of the answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_id: Option<String>,
    /// The model that answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The token counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_details: Option<UsageDetails>,
    /// More JSON of the provider.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub additional_properties: JsonMap,
    /// What the provider gave. It is not in JSON.
    #[serde(skip)]
    pub raw: Raw,
}

impl TextToSpeechResponse {
    /// An answer with these contents.
    #[must_use]
    pub fn new(contents: Vec<Content>) -> Self {
        Self {
            contents,
            ..Self::default()
        }
    }

    /// The bytes of all `data` parts, one after the other.
    ///
    /// # Errors
    ///
    /// The bytes of a part cannot be read.
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut all = Vec::new();
        for content in &self.contents {
            all.extend(content.bytes()?.unwrap_or_default());
        }
        Ok(all)
    }

    /// Joins the updates of a stream. A later value wins.
    ///
    /// # Errors
    ///
    /// Two parts of a content do not fit together.
    pub fn from_updates(updates: impl IntoIterator<Item = TextToSpeechUpdate>) -> Result<Self> {
        let mut all = Self::default();
        let mut contents = Vec::new();
        for update in updates {
            contents.push(update.contents);
            all.response_id = update.response_id.or(all.response_id);
            all.model = update.model.or(all.model);
            all.additional_properties
                .extend(update.additional_properties);
        }
        (all.contents, all.usage_details) = joined(contents.into_iter())?;
        Ok(all)
    }

    /// The whole answer as one update, for a reader of a stream.
    #[must_use]
    pub fn to_updates(&self) -> Vec<TextToSpeechUpdate> {
        vec![TextToSpeechUpdate {
            kind: SpeechUpdateKind::UPDATED,
            contents: with_usage(&self.contents, self.usage_details.as_ref()),
            response_id: self.response_id.clone(),
            model: self.model.clone(),
            additional_properties: self.additional_properties.clone(),
            raw: self.raw.clone(),
        }]
    }
}

/// One part of a stream.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextToSpeechUpdate {
    /// What this update is about.
    pub kind: SpeechUpdateKind,
    /// The next part of the sound.
    pub contents: Vec<Content>,
    /// The id of the answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_id: Option<String>,
    /// The model that answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// More JSON of the provider.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub additional_properties: JsonMap,
    /// What the provider gave. It is not in JSON.
    #[serde(skip)]
    pub raw: Raw,
}

impl TextToSpeechUpdate {
    /// The next part of the sound.
    #[must_use]
    pub fn new(contents: Vec<Content>) -> Self {
        Self {
            contents,
            ..Self::default()
        }
    }
}

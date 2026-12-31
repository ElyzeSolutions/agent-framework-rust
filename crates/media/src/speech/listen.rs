//! Speech becomes text.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Content, JsonMap, Raw, Result, UsageDetails};
use agent_framework_core::{Delivery, ModelCallInfo, ResponseStream};
use serde::{Deserialize, Serialize};

use super::SpeechUpdateKind;
use super::join::{joined, text_of, with_usage};
use crate::names::Names;
use crate::{FileData, ServiceInfo};

/// The parts of a text, and the whole text at the end.
pub type SpeechToTextStream = ResponseStream<SpeechToTextUpdate, SpeechToTextResponse>;

/// Writes down what somebody says.
pub trait SpeechToTextClient: Send + Sync {
    /// The service behind this client.
    fn info(&self) -> &ServiceInfo;

    /// Sends one request. Nothing is sent before the first read of the stream, and a dropped stream stops the request.
    ///
    /// A caller that wants only the whole text calls [`ResponseStream::finish`].
    fn listen(&self, request: SpeechToTextRequest) -> SpeechToTextStream;
}

#[deny(clippy::missing_trait_methods)]
impl<T: SpeechToTextClient + ?Sized> SpeechToTextClient for Arc<T> {
    fn info(&self) -> &ServiceInfo {
        (**self).info()
    }

    fn listen(&self, request: SpeechToTextRequest) -> SpeechToTextStream {
        (**self).listen(request)
    }
}

/// One request.
#[derive(Debug, Clone, Default)]
pub struct SpeechToTextRequest {
    /// The sound. Many services read its format from the ending of the name.
    pub audio: FileData,
    /// The options.
    pub options: SpeechToTextOptions,
    /// How the service sends its answer.
    pub delivery: Delivery,
    /// The run that this request belongs to, with its values, for example headers.
    pub call: ModelCallInfo,
}

impl SpeechToTextRequest {
    /// Asks for the text of this sound.
    #[must_use]
    pub fn new(audio: FileData) -> Self {
        Self {
            audio,
            ..Self::default()
        }
    }

    /// Sets the options.
    #[must_use]
    pub fn with_options(mut self, options: SpeechToTextOptions) -> Self {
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
pub struct SpeechToTextOptions {
    /// The model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The language of the speech, for example `de`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speech_language: Option<String>,
    /// How many samples the sound has in a second.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speech_sample_rate: Option<u32>,
    /// The language of the text. When it is another one than the language of the speech, the service translates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_language: Option<String>,
    /// Names and words that can come in the speech, or the text before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Options of one service. They go into the request as they are.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// An open option can hold a header with a credential, so only the names are shown.
impl fmt::Debug for SpeechToTextOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            model,
            speech_language,
            speech_sample_rate,
            text_language,
            prompt,
            extra,
        } = self;
        f.debug_struct("SpeechToTextOptions")
            .field("model", model)
            .field("speech_language", speech_language)
            .field("speech_sample_rate", speech_sample_rate)
            .field("text_language", text_language)
            .field("prompt", prompt)
            .field("extra", &Names(extra))
            .finish()
    }
}

/// The whole text of a sound.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeechToTextResponse {
    /// The text, and what else the service gave.
    pub contents: Vec<Content>,
    /// Where the text begins in the sound.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<Duration>,
    /// Where the text ends in the sound.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<Duration>,
    /// The id of the answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_id: Option<String>,
    /// The model that answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The token counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_details: Option<UsageDetails>,
    /// More JSON of the provider, for example each word with its time.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub additional_properties: JsonMap,
    /// What the provider gave. It is not in JSON.
    #[serde(skip)]
    pub raw: Raw,
}

impl SpeechToTextResponse {
    /// An answer with this text.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            contents: vec![Content::text(text)],
            ..Self::default()
        }
    }

    /// The text without other contents.
    #[must_use]
    pub fn text(&self) -> String {
        text_of(&self.contents)
    }

    /// Joins the updates of a stream. A later value wins, and the time goes from the first start to the last end.
    ///
    /// # Errors
    ///
    /// Two parts of a content do not fit together.
    pub fn from_updates(updates: impl IntoIterator<Item = SpeechToTextUpdate>) -> Result<Self> {
        let mut all = Self::default();
        let mut contents = Vec::new();
        for update in updates {
            contents.push(update.contents);
            all.response_id = update.response_id.or(all.response_id);
            all.model = update.model.or(all.model);
            all.start = earliest(all.start, update.start);
            all.end = all.end.max(update.end);
            all.additional_properties
                .extend(update.additional_properties);
        }
        (all.contents, all.usage_details) = joined(contents.into_iter())?;
        Ok(all)
    }

    /// The whole answer as one update, for a reader of a stream.
    #[must_use]
    pub fn to_updates(&self) -> Vec<SpeechToTextUpdate> {
        vec![SpeechToTextUpdate {
            kind: SpeechUpdateKind::UPDATED,
            contents: with_usage(&self.contents, self.usage_details.as_ref()),
            start: self.start,
            end: self.end,
            response_id: self.response_id.clone(),
            model: self.model.clone(),
            additional_properties: self.additional_properties.clone(),
            raw: self.raw.clone(),
        }]
    }
}

fn earliest(one: Option<Duration>, other: Option<Duration>) -> Option<Duration> {
    match (one, other) {
        (Some(one), Some(other)) => Some(one.min(other)),
        (one, other) => one.or(other),
    }
}

/// One part of a stream.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeechToTextUpdate {
    /// What this update is about.
    pub kind: SpeechUpdateKind,
    /// The next part of the text.
    pub contents: Vec<Content>,
    /// Where this part begins in the sound.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<Duration>,
    /// Where this part ends in the sound.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<Duration>,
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

impl SpeechToTextUpdate {
    /// The next part of the text.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            contents: vec![Content::text(text)],
            ..Self::default()
        }
    }

    /// The text without other contents.
    #[must_use]
    pub fn text(&self) -> String {
        text_of(&self.contents)
    }
}

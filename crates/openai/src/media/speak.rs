//! The Audio API: a text becomes speech.

use std::sync::Arc;

use agent_framework_core::Delivery;
use agent_framework_core::types::{Content, Error, JsonMap, Raw, Result};
use agent_framework_media::ServiceInfo;
use agent_framework_media::speech::{
    SpeechUpdateKind, TextToSpeechClient, TextToSpeechRequest, TextToSpeechResponse,
    TextToSpeechStream, TextToSpeechUpdate,
};
use agent_framework_transport::TransportResponse;
use serde_json::Value;

use super::connection::{Call, Connection, fields};
use super::start::has_events;
use super::{client, usage};
use crate::client::Api;
use crate::response::errors::failed;
use crate::response::json::Fields as _;
use crate::response::stream::{self, End, ReadEvents};
use crate::response::{Interrupted, RawJson, ServiceError};

/// The settings of the Audio API for text to speech.
static AUDIO: Api = Api {
    openai_models: &["OPENAI_TEXT_TO_SPEECH_MODEL"],
    azure_models: &["AZURE_OPENAI_TEXT_TO_SPEECH_MODEL"],
    azure_version: "2025-04-01-preview",
    by_deployment: true,
};

/// The service has no voice of its own choice.
const VOICE: &str = "alloy";

/// Reads a text aloud with the Audio API. A clone is the same client.
///
/// Without a voice, the client asks for `alloy`. Without a format, the sound is `mp3`. The models `tts-1` and `tts-1-hd` give only a whole
/// sound. The open option `instructions` says how the voice speaks.
///
/// The service has no option for the language, the pitch and the volume, so the client does not send them.
#[derive(Clone)]
pub struct OpenAiTextToSpeechClient(Arc<Connection>);

/// What a builder has only for text to speech.
#[derive(Debug, Default)]
pub struct TextToSpeechApi(());

client!(
    OpenAiTextToSpeechClient,
    OpenAiTextToSpeechClientBuilder,
    TextToSpeechApi,
    &AUDIO,
    "read the text aloud"
);

impl OpenAiTextToSpeechClientBuilder {
    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<OpenAiTextToSpeechClient> {
        Ok(OpenAiTextToSpeechClient(self.open()?.0))
    }
}

impl TextToSpeechClient for OpenAiTextToSpeechClient {
    fn info(&self) -> &ServiceInfo {
        &self.0.info
    }

    fn speak(&self, request: TextToSpeechRequest) -> TextToSpeechStream {
        let connection = Arc::clone(&self.0);
        let stop = request.call.stop.clone();
        let mut answer = TextToSpeechStream::from_future(speak(connection, request));
        answer.follow(&stop);
        answer
    }
}

async fn speak(
    connection: Arc<Connection>,
    request: TextToSpeechRequest,
) -> Result<TextToSpeechStream> {
    let options = &request.options;
    let model = connection.model(options.model.as_deref())?.to_owned();
    let streamed = request.delivery == Delivery::Streamed && !model.starts_with("tts-1");
    let format = options.audio_format.as_deref().map(format_name);
    let voice = options.voice.as_deref().unwrap_or(VOICE);
    let fields = fields(
        [
            ("model", Some(model.as_str().into())),
            ("input", Some(request.text.as_str().into())),
            ("voice", Some(voice.into())),
            ("response_format", format.map(Value::from)),
            ("speed", options.speed.map(Value::from)),
            ("stream_format", streamed.then(|| "sse".into())),
        ],
        &options.extra,
    );
    let media_type = media_type(&fields);
    let about = Call::new(&options.extra, &request.call);
    let about = if streamed {
        about.events()
    } else {
        about.accept("application/octet-stream")
    };
    let sent = connection.post("audio/speech", Some(&model), &fields, about)?;
    let mut answer = connection.send(sent).await?;
    if streamed {
        let (is_events, body) = has_events(&connection, answer.body).await?;
        if is_events {
            let parts = Parts {
                connection,
                model,
                media_type,
                updates: Vec::new(),
                end: End::Open,
            };
            return Ok(stream::read(body, parts));
        }
        answer = TransportResponse::new(answer.status, answer.headers, body);
    }
    let sound = connection.body(answer).await?;
    let response = TextToSpeechResponse {
        contents: vec![Content::data(sound.as_bytes(), media_type)],
        model: Some(model),
        raw: Raw::new(sound),
        ..TextToSpeechResponse::default()
    };
    Ok(match request.delivery {
        Delivery::Whole => TextToSpeechStream::from_response(response),
        Delivery::Streamed => {
            TextToSpeechStream::from_response_with(response, TextToSpeechResponse::to_updates)
        }
    })
}

/// The name of a format at the service. A name that is not known goes to the service as it is.
fn format_name(format: &str) -> String {
    match format.to_ascii_lowercase().as_str() {
        "audio/mpeg" => "mp3",
        "audio/opus" => "opus",
        "audio/aac" => "aac",
        "audio/flac" => "flac",
        "audio/wav" => "wav",
        "audio/l16" | "audio/pcm" => "pcm",
        other => other,
    }
    .to_owned()
}

fn media_type(fields: &JsonMap) -> &'static str {
    match fields.get("response_format").and_then(Value::as_str) {
        None | Some("mp3") => "audio/mpeg",
        Some("opus") => "audio/opus",
        Some("aac") => "audio/aac",
        Some("flac") => "audio/flac",
        Some("wav") => "audio/wav",
        Some("pcm") => "audio/l16",
        Some(_) => "application/octet-stream",
    }
}

/// Reads the events of one sound.
struct Parts {
    connection: Arc<Connection>,
    model: String,
    media_type: &'static str,
    updates: Vec<TextToSpeechUpdate>,
    end: End,
}

impl ReadEvents for Parts {
    type Update = TextToSpeechUpdate;
    type Answer = TextToSpeechResponse;

    fn read(&mut self, json: &RawJson, name: &str) -> Result<Option<TextToSpeechUpdate>> {
        let event: Value = json.parse()?;
        let mut update = TextToSpeechUpdate {
            model: Some(self.model.clone()),
            ..TextToSpeechUpdate::default()
        };
        match event.kind() {
            "speech.audio.delta" => {
                let sound = event.text("audio").unwrap_or_default();
                let address = format!("data:{};base64,{sound}", self.media_type);
                let content = Content::uri(address, Some(self.media_type))?;
                update.contents.push(content);
            }
            "speech.audio.done" => {
                update.kind = SpeechUpdateKind::SESSION_CLOSE;
                let counts = event.field("usage").and_then(usage::read);
                update.contents.extend(counts.map(Content::usage));
                self.end = End::Reached;
            }
            kind if kind == "error" || name == "error" || event.field("error").is_some() => {
                return Err(failed(ServiceError::read(&event)));
            }
            _ => return Ok(None),
        }
        self.updates.push(update.clone());
        update.raw = Raw::new(json.clone());
        Ok(Some(update))
    }

    fn end(&self) -> End {
        self.end
    }

    fn interrupted(&self) -> Interrupted {
        Interrupted::after(self.updates.len())
    }

    fn finish(self) -> Result<TextToSpeechResponse> {
        TextToSpeechResponse::from_updates(self.updates)
    }

    fn explain(&self, error: Error) -> Error {
        self.connection.explain(error)
    }
}

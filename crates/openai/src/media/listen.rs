//! The Audio API: speech becomes text.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Delivery;
use agent_framework_core::types::{Content, Error, JsonMap, MergeMode, Raw, Result};
use agent_framework_media::speech::{
    SpeechToTextClient, SpeechToTextOptions, SpeechToTextRequest, SpeechToTextResponse,
    SpeechToTextStream, SpeechToTextUpdate, SpeechUpdateKind,
};
use agent_framework_media::{FileData, ServiceInfo, extension_of};
use agent_framework_transport::TransportResponse;
use serde_json::Value;

use super::connection::{Call, Connection, fields};
use super::form;
use super::start::has_events;
use super::{client, usage};
use crate::client::Api;
use crate::response::errors::{failed, read_error};
use crate::response::json::Fields as _;
use crate::response::stream::{self, End, ReadEvents};
use crate::response::{Interrupted, RawJson};

/// The settings of the Audio API for speech to text.
static AUDIO: Api = Api {
    openai_models: &["OPENAI_SPEECH_TO_TEXT_MODEL"],
    azure_models: &["AZURE_OPENAI_SPEECH_TO_TEXT_MODEL"],
    azure_version: "2025-04-01-preview",
    by_deployment: true,
};

/// Writes down what somebody says, with the Audio API. A clone is the same client.
///
/// When the language of the text is another one than the language of the speech, the client asks for a translation. The service
/// translates only to English, and it gives a translation as a whole.
///
/// The model `whisper-1` always gives a whole text. The open option `timestamp_granularities` asks for the time of words, and
/// `response_format` for subtitles (`srt`, `vtt`). The segments and the words are in the additional properties of the answer.
///
/// The service has no option for the sample rate: the format of the sound says it.
#[derive(Clone)]
pub struct OpenAiSpeechToTextClient(Arc<Connection>);

/// What a builder has only for speech to text.
#[derive(Debug, Default)]
pub struct SpeechToTextApi(());

client!(
    OpenAiSpeechToTextClient,
    OpenAiSpeechToTextClientBuilder,
    SpeechToTextApi,
    &AUDIO,
    "write down the speech"
);

impl OpenAiSpeechToTextClientBuilder {
    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<OpenAiSpeechToTextClient> {
        Ok(OpenAiSpeechToTextClient(self.open()?.0))
    }
}

impl SpeechToTextClient for OpenAiSpeechToTextClient {
    fn info(&self) -> &ServiceInfo {
        &self.0.info
    }

    fn listen(&self, request: SpeechToTextRequest) -> SpeechToTextStream {
        let connection = Arc::clone(&self.0);
        let stop = request.call.stop.clone();
        let mut answer = SpeechToTextStream::from_future(listen(connection, request));
        answer.follow(&stop);
        answer
    }
}

async fn listen(
    connection: Arc<Connection>,
    request: SpeechToTextRequest,
) -> Result<SpeechToTextStream> {
    let options = &request.options;
    let model = connection.model(options.model.as_deref())?.to_owned();
    let is_translation = is_translation(options);
    let streamed = request.delivery == Delivery::Streamed && !is_translation;
    let language = options
        .speech_language
        .as_deref()
        .filter(|_| !is_translation);
    let fields = fields(
        [
            ("model", Some(model.as_str().into())),
            ("language", language.map(Value::from)),
            ("prompt", options.prompt.as_deref().map(Value::from)),
            ("stream", streamed.then(|| true.into())),
        ],
        &options.extra,
    );
    let mut form = form::of(&fields);
    let audio = &request.audio;
    form::add_file(&mut form, "file", &file_name(audio), audio);
    let path = if is_translation {
        "audio/translations"
    } else {
        "audio/transcriptions"
    };
    let about = Call::new(&options.extra, &request.call);
    let about = if streamed { about.events() } else { about };
    let sent = connection.post_form(path, Some(&model), form, about)?;
    let is_plain = fields.get("response_format").and_then(Value::as_str);
    let is_plain = is_plain.is_some_and(|format| ["text", "srt", "vtt"].contains(&format));
    let is_whole = request.delivery == Delivery::Whole;
    // The sound can be large, and the answer can take minutes.
    drop(request);

    let mut answer = connection.send(sent).await?;
    if streamed {
        let (is_events, body) = has_events(&connection, answer.body).await?;
        if is_events {
            let parts = Parts::new(connection, model);
            return Ok(stream::read(body, parts));
        }
        answer = TransportResponse::new(answer.status, answer.headers, body);
    }
    let body = connection.body(answer).await?;
    let response = whole(body, model, is_plain).map_err(|error| connection.explain(error))?;
    Ok(if is_whole {
        SpeechToTextStream::from_response(response)
    } else {
        SpeechToTextStream::from_response_with(response, SpeechToTextResponse::to_updates)
    })
}

fn is_translation(options: &SpeechToTextOptions) -> bool {
    let text = options.text_language.as_deref();
    text.is_some_and(|text| options.speech_language.as_deref() != Some(text))
}

/// The service reads the format of the sound from the ending of this name.
fn file_name(audio: &FileData) -> String {
    let name = audio.name.clone().filter(|name| !name.is_empty());
    name.unwrap_or_else(|| {
        let ending = match audio.media_type.as_deref() {
            // The usual ending of such a sound is one that the service does not know.
            Some("audio/webm") => Some("webm"),
            Some("audio/x-wav" | "audio/wave" | "audio/vnd.wave") => Some("wav"),
            Some("audio/x-m4a") => Some("m4a"),
            Some("audio/mp3") => Some("mp3"),
            Some(media_type) => extension_of(media_type).filter(|ending| *ending != "bin"),
            None => ending_of(&audio.bytes),
        };
        format!("audio.{}", ending.unwrap_or("mp3"))
    })
}

/// Two containers that can also be a video, so their first bytes do not say a media type.
fn ending_of(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return Some("webm");
    }
    (bytes.get(4..8) == Some(b"ftyp")).then_some("m4a")
}

fn seconds(value: &Value, name: &str) -> Option<Duration> {
    let seconds = value.field(name)?.as_f64()?;
    Duration::try_from_secs_f64(seconds).ok()
}

fn whole(body: RawJson, model: String, is_plain: bool) -> Result<SpeechToTextResponse> {
    let fields = match body.parse::<JsonMap>() {
        Ok(fields) => fields,
        Err(_) if is_plain => {
            let text = String::from_utf8_lossy(body.as_bytes()).into_owned();
            let mut response = SpeechToTextResponse::new(text);
            response.model = Some(model);
            response.raw = Raw::new(body);
            return Ok(response);
        }
        Err(error) => return Err(error),
    };
    let mut fields = fields;
    let Some(Value::String(text)) = fields.remove("text") else {
        return Err(failed(NoText));
    };
    let counts = fields.remove("usage").unwrap_or_default();
    let all = Value::Object(fields);
    let mut times = all.list("segments");
    if times.is_empty() {
        times = all.list("words");
    }
    let (start, end) = (times.first(), times.last());
    let (start, end) = (
        start.and_then(|it| seconds(it, "start")),
        end.and_then(|it| seconds(it, "end")),
    );
    let additional_properties = match all {
        Value::Object(fields) => fields,
        _ => JsonMap::new(),
    };
    Ok(SpeechToTextResponse {
        contents: vec![Content::text(text)],
        start,
        end,
        response_id: None,
        model: Some(model),
        usage_details: usage::read(&counts),
        additional_properties,
        raw: Raw::new(body),
    })
}

/// The service sent JSON without a text.
#[derive(Debug)]
struct NoText;

impl std::fmt::Display for NoText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the answer has no text")
    }
}

impl std::error::Error for NoText {}

/// Reads the events of one text.
struct Parts {
    connection: Arc<Connection>,
    model: String,
    updates: Vec<SpeechToTextUpdate>,
    /// The text of all parts so far.
    text: String,
    end: End,
}

impl Parts {
    fn new(connection: Arc<Connection>, model: String) -> Self {
        Self {
            connection,
            model,
            updates: Vec::new(),
            text: String::new(),
            end: End::Open,
        }
    }

    /// What a reader misses of the whole text: nothing, its end, or all of it when the service corrected a part.
    fn rest(&self, whole: &str) -> Option<Content> {
        match whole.strip_prefix(self.text.as_str()) {
            Some("") => None,
            Some(rest) => Some(Content::text(rest)),
            None => Some(Content::text(whole).with_merge_mode(MergeMode::Replace)),
        }
    }
}

impl ReadEvents for Parts {
    type Update = SpeechToTextUpdate;
    type Answer = SpeechToTextResponse;

    fn read(&mut self, json: &RawJson, name: &str) -> Result<Option<SpeechToTextUpdate>> {
        let event: Value = json.parse()?;
        let mut update = SpeechToTextUpdate {
            model: Some(self.model.clone()),
            ..SpeechToTextUpdate::default()
        };
        match event.kind() {
            "transcript.text.delta" => {
                let text = event.text("delta").unwrap_or_default();
                self.text.push_str(text);
                update.contents.push(Content::text(text));
            }
            // It repeats a text that came already, and says when it was.
            "transcript.text.segment" => {
                update.start = seconds(&event, "start");
                update.end = seconds(&event, "end");
            }
            "transcript.text.done" => {
                update.kind = SpeechUpdateKind::SESSION_CLOSE;
                let text = event.filled("text");
                update
                    .contents
                    .extend(text.and_then(|text| self.rest(text)));
                let counts = event.field("usage").and_then(usage::read);
                update.contents.extend(counts.map(Content::usage));
                self.end = End::Reached;
            }
            kind if kind == "error" || name == "error" || event.field("error").is_some() => {
                return Err(failed(read_error(&event)));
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

    fn finish(self) -> Result<SpeechToTextResponse> {
        SpeechToTextResponse::from_updates(self.updates)
    }

    fn explain(&self, error: Error) -> Error {
        self.connection.explain(error)
    }
}

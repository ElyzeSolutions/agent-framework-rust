//! Turns the events of the service into messages.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{Content, ErrorContent, JsonMap, Raw, Result};
use agent_framework_media::realtime::{
    Answered, AnsweredItem, AudioFormat, Heard, Problem, RealtimeItem, RealtimeOptions,
    ResponseStatus, Said, ServerBody, ServerMessage, ServerMessageKind as Kind,
    TranscriptionOptions,
};
use bytes::Bytes;
use serde_json::Value;

use super::items;
use crate::media::usage;
use crate::response::RawJson;
use crate::response::json::Fields as _;

/// The format of the service when nobody chose one.
const PCM: &str = "audio/pcm";

type Options = Mutex<Option<Arc<RealtimeOptions>>>;

/// Reads one event. The options of the session change when the service says so.
pub(super) fn message(text: Bytes, options: &Options) -> Result<ServerMessage> {
    let raw = RawJson(text);
    let event: Value = raw.tolerant(|raw| raw.parse())?;
    let (kind, body) = read(&event, options);
    Ok(ServerMessage {
        id: event.name("event_id"),
        kind,
        body,
        raw: Raw::new(raw),
    })
}

fn read(event: &Value, options: &Options) -> (Kind, ServerBody) {
    // The names with `audio` in the second place are the ones of the first version of the API. Many other services still send them.
    match event.kind() {
        "error" => (Kind::ERROR, ServerBody::Problem(problem(event))),
        "session.created" | "session.updated" => {
            if let Some(session) = event.field("session") {
                note(session, options);
            }
            (Kind::RAW, ServerBody::Raw)
        }
        "response.created" => (Kind::RESPONSE_CREATED, response(event, options)),
        "response.done" => (Kind::RESPONSE_DONE, response(event, options)),
        "response.output_item.added" => item(Kind::RESPONSE_ITEM_ADDED, event, options),
        "response.output_item.done" => item(Kind::RESPONSE_ITEM_DONE, event, options),
        "conversation.item.added" | "conversation.item.created" => {
            item(Kind::ITEM_ADDED, event, options)
        }
        "conversation.item.done" => item(Kind::ITEM_DONE, event, options),
        "response.output_audio.delta" | "response.audio.delta" => {
            let sound = event.filled("delta");
            let sound = sound.and_then(|sound| items::audio(sound, &media_type(options)));
            let mut said = said(event, None);
            said.audio = sound;
            (Kind::OUTPUT_AUDIO_DELTA, ServerBody::Said(said))
        }
        "response.output_audio.done" | "response.audio.done" => {
            (Kind::OUTPUT_AUDIO_DONE, ServerBody::Said(said(event, None)))
        }
        "response.output_audio_transcript.delta" | "response.audio_transcript.delta" => {
            let said = said(event, Some("delta"));
            (Kind::OUTPUT_TRANSCRIPTION_DELTA, ServerBody::Said(said))
        }
        "response.output_audio_transcript.done" | "response.audio_transcript.done" => {
            let said = said(event, Some("transcript"));
            (Kind::OUTPUT_TRANSCRIPTION_DONE, ServerBody::Said(said))
        }
        "response.output_text.delta" | "response.text.delta" => {
            let said = said(event, Some("delta"));
            (Kind::OUTPUT_TEXT_DELTA, ServerBody::Said(said))
        }
        "response.output_text.done" | "response.text.done" => {
            let said = said(event, Some("text"));
            (Kind::OUTPUT_TEXT_DONE, ServerBody::Said(said))
        }
        "conversation.item.input_audio_transcription.delta" => {
            heard(Kind::INPUT_TRANSCRIPTION_DELTA, event, "delta")
        }
        "conversation.item.input_audio_transcription.completed" => {
            heard(Kind::INPUT_TRANSCRIPTION_COMPLETED, event, "transcript")
        }
        "conversation.item.input_audio_transcription.failed" => {
            heard(Kind::INPUT_TRANSCRIPTION_FAILED, event, "transcript")
        }
        "input_audio_buffer.speech_started" => heard(Kind::INPUT_SPEECH_STARTED, event, ""),
        "input_audio_buffer.speech_stopped" => heard(Kind::INPUT_SPEECH_STOPPED, event, ""),
        "response.mcp_call.in_progress" => work("mcp_call_in_progress", event),
        "response.mcp_call.completed" => work("mcp_call_completed", event),
        "response.mcp_call.failed" => work("mcp_call_failed", event),
        "mcp_list_tools.in_progress" => work("mcp_list_tools_in_progress", event),
        "mcp_list_tools.completed" => work("mcp_list_tools_completed", event),
        "mcp_list_tools.failed" => work("mcp_list_tools_failed", event),
        _ => (Kind::RAW, ServerBody::Raw),
    }
}

fn known(options: &Options) -> Option<Arc<RealtimeOptions>> {
    let options = options.lock().unwrap_or_else(PoisonError::into_inner);
    options.clone()
}

/// The format in which the model speaks.
fn media_type(options: &Options) -> String {
    let format = known(options).and_then(|options| options.output_format.clone());
    format.map_or_else(|| PCM.to_owned(), |format| format.media_type)
}

fn index(event: &Value, name: &str) -> Option<u32> {
    event.number(name)?.try_into().ok()
}

fn error(error: &Value) -> Content {
    let message = error.name("message").or_else(|| error.name("type"));
    let content = ErrorContent {
        message,
        error_code: error.name("code"),
        error_details: error.name("param"),
    };
    content.into()
}

fn problem(event: &Value) -> Problem {
    let details = event.field("error");
    Problem {
        error: details.map(error),
        cause_id: details.and_then(|details| details.name("event_id")),
    }
}

fn said(event: &Value, words: Option<&str>) -> Said {
    Said {
        response_id: event.name("response_id"),
        item_id: event.name("item_id"),
        output_index: index(event, "output_index"),
        content_index: index(event, "content_index"),
        text: words.and_then(|name| event.text(name)).map(str::to_owned),
        audio: None,
    }
}

fn heard(kind: Kind, event: &Value, words: &str) -> (Kind, ServerBody) {
    let heard = Heard {
        item_id: event.name("item_id"),
        content_index: index(event, "content_index"),
        text: event.text(words).map(str::to_owned),
        usage_details: event.field("usage").and_then(usage::read),
        error: event.field("error").map(error),
    };
    (kind, ServerBody::Heard(heard))
}

fn item(kind: Kind, event: &Value, options: &Options) -> (Kind, ServerBody) {
    let item = event.field("item");
    let item = item.and_then(|item| items::read(item, &media_type(options)));
    // An item of the conversation that nobody can read says nothing.
    if item.is_none() && [Kind::ITEM_ADDED, Kind::ITEM_DONE].contains(&kind) {
        return (Kind::RAW, ServerBody::Raw);
    }
    let body = AnsweredItem {
        response_id: event.name("response_id"),
        output_index: index(event, "output_index"),
        item,
    };
    (kind, ServerBody::Item(body))
}

/// How far the service is with a tool of an MCP server.
fn work(kind: &'static str, event: &Value) -> (Kind, ServerBody) {
    let item = event.name("item_id").map(|id| RealtimeItem {
        id: Some(id),
        ..RealtimeItem::default()
    });
    let body = AnsweredItem {
        response_id: None,
        output_index: index(event, "output_index"),
        item,
    };
    (kind.into(), ServerBody::Item(body))
}

fn response(event: &Value, options: &Options) -> ServerBody {
    let Some(response) = event.field("response") else {
        return ServerBody::Response(Box::default());
    };
    let output = part(response, &["audio", "output"]);
    let output_format = output.field("format").and_then(format);
    let media_type = output_format.as_ref();
    let media_type = media_type.map(|format| format.media_type.clone());
    let media_type = media_type.unwrap_or_else(|| self::media_type(options));
    let items = response.list("output").iter();
    let status = response.name("status").map(ResponseStatus::from);
    let failure = part(response, &["status_details", "error"]);
    let metadata = response.field("metadata").and_then(Value::as_object);
    ServerBody::Response(Box::new(Answered {
        response_id: response.name("id"),
        status,
        error: (!failure.is_null()).then(|| error(failure)),
        items: items
            .filter_map(|item| items::read(item, &media_type))
            .collect(),
        usage_details: response.field("usage").and_then(usage::read),
        output_format,
        voice: output.name("voice"),
        output_modalities: texts(response, "output_modalities"),
        max_output_tokens: index(response, "max_output_tokens"),
        metadata: metadata.cloned().unwrap_or_else(JsonMap::new),
    }))
}

/// A value inside of other objects, or `null`.
fn part<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    path.iter()
        .try_fold(value, |value, name| value.field(name))
        .unwrap_or(&Value::Null)
}

fn texts(value: &Value, name: &str) -> Vec<String> {
    let texts = value.list(name).iter().filter_map(Value::as_str);
    texts.map(str::to_owned).collect()
}

fn format(format: &Value) -> Option<AudioFormat> {
    let media_type = format.filled("type")?;
    let rate = index(format, "rate");
    // The formats of telephones have one rate, and the service does not say it.
    let rate = rate.unwrap_or(if media_type == PCM { 24_000 } else { 8_000 });
    Some(AudioFormat::new(media_type, rate))
}

/// Takes over what the service says about a conversation. It does not give the tools back as they were, so they stay.
fn note(session: &Value, options: &Options) {
    if session.kind() == "transcription" {
        return;
    }
    let input = part(session, &["audio", "input"]);
    let output = part(session, &["audio", "output"]);
    let transcription = input.field("transcription");
    let transcription = transcription.map(|writer| TranscriptionOptions {
        model: writer.name("model"),
        language: writer.name("language"),
        prompt: writer.name("prompt"),
    });
    let confirmed = RealtimeOptions {
        model: session.name("model"),
        instructions: session.name("instructions"),
        input_format: input.field("format").and_then(format),
        output_format: output.field("format").and_then(format),
        transcription,
        voice: output.name("voice"),
        output_modalities: texts(session, "output_modalities"),
        max_output_tokens: index(session, "max_output_tokens"),
        ..RealtimeOptions::default()
    };
    let mut known = options.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = known.as_deref().cloned().unwrap_or_default();
    all.update(&confirmed);
    *known = Some(Arc::new(all));
}

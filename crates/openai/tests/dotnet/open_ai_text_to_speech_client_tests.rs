//! `OpenAITextToSpeechClientTests.cs`

use agent_framework_core::types::{ContentKind, ErrorKind, UsageDetails};
use agent_framework_core::{Delivery, StopToken};
use agent_framework_media::speech::{
    SpeechUpdateKind, TextToSpeechClient as _, TextToSpeechOptions, TextToSpeechRequest,
    TextToSpeechResponse, TextToSpeechUpdate,
};
use agent_framework_openai::client::Environment;
use agent_framework_openai::media::OpenAiTextToSpeechClient;
use agent_framework_openai::response::RawJson;
use agent_framework_testkit::{FakeTransport, HttpReply};
use futures_util::TryStreamExt as _;
use http::StatusCode;
use serde_json::{Value, json};

use crate::media::speaker;
use crate::requests::run;

const SOUND: &str = "fake-audio-bytes";

fn sounds() -> FakeTransport {
    FakeTransport::new().reply(HttpReply::status(StatusCode::OK, SOUND))
}

fn speak(service: &FakeTransport, options: TextToSpeechOptions) -> TextToSpeechResponse {
    let request = TextToSpeechRequest::new("Hello world").with_options(options);
    let request = request.with_delivery(Delivery::Whole);
    run(speaker(service, "tts-1").speak(request).finish()).unwrap()
}

/// The request had these fields, and the answer has the sound with this media type.
fn assert_speaks(options: TextToSpeechOptions, body: &Value, media_type: &str) {
    let service = sounds();
    let response = speak(&service, options);
    assert_eq!(service.paths(), ["POST audio/speech"]);
    assert_eq!(service.bodies()[0], *body);
    assert_eq!(response.model.as_deref(), Some("tts-1"));
    assert!(!response.raw.is_empty());
    assert_eq!(response.contents.len(), 1);
    assert_eq!(response.contents[0].media_type(), Some(media_type));
    assert_eq!(response.bytes().unwrap(), SOUND.as_bytes());
}

#[test]
fn as_i_text_to_speech_client_audio_client_produces_expected_metadata() {
    let builder = OpenAiTextToSpeechClient::builder().environment(Environment::empty());
    let builder = builder.base_url("http://localhost/some/endpoint");
    let client = builder.api_key("key").model("tts-1").build().unwrap();
    let info = client.info();
    assert_eq!(info.provider.as_deref(), Some("openai"));
    assert_eq!(info.url.as_deref(), Some("http://localhost/some/endpoint/"));
    assert_eq!(info.default_model.as_deref(), Some("tts-1"));
}

#[test]
fn get_audio_async_default_voice_basic_request_response() {
    let body = json!({"model": "tts-1", "input": "Hello world", "voice": "alloy"});
    assert_speaks(TextToSpeechOptions::default(), &body, "audio/mpeg");
}

#[test]
fn get_audio_async_custom_voice_sets_voice() {
    let options = TextToSpeechOptions {
        voice: Some("nova".into()),
        ..TextToSpeechOptions::default()
    };
    let body = json!({"model": "tts-1", "input": "Hello world", "voice": "nova"});
    assert_speaks(options, &body, "audio/mpeg");
}

#[test]
fn get_audio_async_speed_mapping_sets_speed_ratio() {
    let options = TextToSpeechOptions {
        speed: Some(1.5),
        ..TextToSpeechOptions::default()
    };
    let body = json!({"model": "tts-1", "input": "Hello world", "voice": "alloy", "speed": 1.5});
    assert_speaks(options, &body, "audio/mpeg");
}

#[test]
fn get_audio_async_audio_format_sets_format_and_media_type() {
    let formats = [
        ("opus", "audio/opus"),
        ("wav", "audio/wav"),
        ("mp3", "audio/mpeg"),
        ("aac", "audio/aac"),
        ("flac", "audio/flac"),
        ("pcm", "audio/l16"),
    ];
    for (format, media_type) in formats {
        // A media type says the same as the name of the service.
        for name in [format, media_type] {
            let options = TextToSpeechOptions {
                audio_format: Some(name.into()),
                ..TextToSpeechOptions::default()
            };
            let body = json!({
                "model": "tts-1", "input": "Hello world", "voice": "alloy", "response_format": format,
            });
            assert_speaks(options, &body, media_type);
        }
    }
}

#[test]
fn get_audio_async_strongly_typed_options_all_sent() {
    let Value::Object(extra) = json!({"speed": 1.5, "response_format": "opus"}) else {
        unreachable!();
    };
    let options = TextToSpeechOptions {
        voice: Some("echo".into()),
        extra,
        ..TextToSpeechOptions::default()
    };
    let body = json!({
        "model": "tts-1", "input": "Hello world", "voice": "echo", "speed": 1.5, "response_format": "opus",
    });
    assert_speaks(options, &body, "audio/opus");
}

fn assert_stops(delivery: Delivery) {
    let service = sounds();
    let mut request = TextToSpeechRequest::new("Hello world").with_delivery(delivery);
    let stop = StopToken::new();
    stop.stop("the person left");
    request.call.stop = stop;
    let mut stream = speaker(&service, "tts-1").speak(request);
    let error = run(stream.try_next()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(service.sent().is_empty());
}

#[test]
fn get_audio_async_cancelled_throws() {
    assert_stops(Delivery::Whole);
}

#[test]
fn get_streaming_audio_async_cancelled_throws() {
    assert_stops(Delivery::Streamed);
}

fn updates(service: &FakeTransport, model: &str) -> Vec<TextToSpeechUpdate> {
    let request = TextToSpeechRequest::new("Hello streaming").with_delivery(Delivery::Streamed);
    run(speaker(service, model).speak(request).try_collect()).unwrap()
}

#[test]
fn get_streaming_audio_async_falls_back_to_non_streaming() {
    let service = sounds();
    let updates = updates(&service, "tts-1");
    let body = json!({"model": "tts-1", "input": "Hello streaming", "voice": "alloy"});
    assert_eq!(service.bodies(), [body]);
    assert_eq!(updates.len(), 1);
    assert!(!updates[0].raw.is_empty());
    assert_eq!(updates[0].kind, SpeechUpdateKind::UPDATED);
    assert_eq!(updates[0].contents.len(), 1);
    let content = &updates[0].contents[0];
    assert_eq!(content.media_type(), Some("audio/mpeg"));
    assert_eq!(content.bytes().unwrap().unwrap(), SOUND.as_bytes());
}

#[test]
fn get_streaming_audio_async_streaming_model_yields_multiple_chunks_and_usage() {
    let events = concat!(
        "event: speech.audio.delta\n",
        "data: {\"type\":\"speech.audio.delta\",\"audio\":\"AQIDBA==\"}\n\n",
        "event: speech.audio.delta\n",
        "data: {\"type\":\"speech.audio.delta\",\"audio\":\"BQYHCA==\"}\n\n",
        "event: speech.audio.done\n",
        "data: {\"type\":\"speech.audio.done\",\"usage\":{\"input_tokens\":5,\"output_tokens\":10,\"total_tokens\":15}}\n\n",
        "data: [DONE]\n\n",
    );
    let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, events));
    let model = "gpt-4o-mini-tts";
    let updates = updates(&service, model);
    let body = json!({
        "model": model, "input": "Hello streaming", "voice": "alloy", "stream_format": "sse",
    });
    assert_eq!(service.bodies(), [body]);
    let [first, second, done] = updates.as_slice() else {
        panic!("{updates:?}");
    };
    for (update, bytes) in [(first, [1, 2, 3, 4]), (second, [5, 6, 7, 8])] {
        assert_eq!(update.kind, SpeechUpdateKind::UPDATING);
        assert_eq!(update.model.as_deref(), Some(model));
        assert!(update.raw.get::<RawJson>().is_some());
        assert_eq!(update.contents[0].media_type(), Some("audio/mpeg"));
        assert_eq!(update.contents[0].bytes().unwrap().unwrap(), bytes);
    }
    assert_eq!(done.kind, SpeechUpdateKind::SESSION_CLOSE);
    assert_eq!(done.model.as_deref(), Some(model));
    assert!(done.raw.get::<RawJson>().is_some());
    let ContentKind::Usage(usage) = &done.contents[0].kind else {
        panic!("{done:?}");
    };
    assert_eq!(usage.usage_details.get(UsageDetails::INPUT), Some(5));
    assert_eq!(usage.usage_details.get(UsageDetails::OUTPUT), Some(10));
    assert_eq!(usage.usage_details.get(UsageDetails::TOTAL), Some(15));
}

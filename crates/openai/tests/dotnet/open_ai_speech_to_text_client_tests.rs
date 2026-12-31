//! `OpenAISpeechToTextClientTests.cs`

use std::time::Duration;

use agent_framework_core::types::{ContentKind, ErrorKind, UsageDetails};
use agent_framework_core::{Delivery, StopToken};
use agent_framework_media::FileData;
use agent_framework_media::speech::{
    SpeechToTextClient as _, SpeechToTextOptions, SpeechToTextRequest, SpeechToTextUpdate,
    SpeechUpdateKind,
};
use agent_framework_openai::client::Environment;
use agent_framework_openai::media::OpenAiSpeechToTextClient;
use agent_framework_openai::response::RawJson;
use agent_framework_testkit::{FakeTransport, HttpReply};
use futures_util::TryStreamExt as _;
use http::StatusCode;
use serde_json::{Value, json};

use crate::media::{fields, listener, sent_files};
use crate::requests::run;

const SENTENCE: &str = "I finally got back to the gym the other day.";
const MODEL: &str = "gpt-4o-transcribe";

fn says(text: &str) -> FakeTransport {
    FakeTransport::new().reply(HttpReply::json(&json!({"text": text})))
}

fn request(options: SpeechToTextOptions, delivery: Delivery) -> SpeechToTextRequest {
    let request = SpeechToTextRequest::new(FileData::new([1, 2].as_slice()));
    request.with_options(options).with_delivery(delivery)
}

fn languages(speech: Option<&str>, text: Option<&str>) -> SpeechToTextOptions {
    SpeechToTextOptions {
        speech_language: speech.map(Into::into),
        text_language: text.map(Into::into),
        ..SpeechToTextOptions::default()
    }
}

fn updates(
    service: &FakeTransport,
    model: &str,
    options: SpeechToTextOptions,
) -> Vec<SpeechToTextUpdate> {
    let client = listener(service, model);
    let stream = client.listen(request(options, Delivery::Streamed));
    run(stream.try_collect()).unwrap()
}

fn pairs(fields: &[(&str, &str)]) -> Vec<(String, String)> {
    let fields = fields.iter();
    fields
        .map(|(name, text)| ((*name).into(), (*text).into()))
        .collect()
}

const LANGUAGES: [(&str, Option<&str>); 4] = [
    ("pt", None),
    ("en", None),
    ("en", Some("en")),
    ("pt", Some("pt")),
];

#[test]
fn as_i_speech_to_text_client_audio_client_produces_expected_metadata() {
    let builder = OpenAiSpeechToTextClient::builder().environment(Environment::empty());
    let builder = builder.base_url("http://localhost/some/endpoint");
    let client = builder
        .api_key("key")
        .model("amazingModel")
        .build()
        .unwrap();
    let info = client.info();
    assert_eq!(info.provider.as_deref(), Some("openai"));
    assert_eq!(info.url.as_deref(), Some("http://localhost/some/endpoint/"));
    assert_eq!(info.default_model.as_deref(), Some("amazingModel"));
}

#[test]
fn get_text_async_basic_request_response() {
    for (speech, text) in LANGUAGES {
        let service = says(SENTENCE);
        let client = listener(&service, MODEL);
        let request = request(languages(Some(speech), text), Delivery::Whole);
        let response = run(client.listen(request).finish()).unwrap();
        assert_eq!(response.text(), SENTENCE);
        assert!(response.raw.get::<RawJson>().is_some());
        assert_eq!(service.paths(), ["POST audio/transcriptions"]);
        let expected = pairs(&[("language", speech), ("model", MODEL)]);
        assert_eq!(fields(&service.sent()[0]), expected);
    }
}

fn assert_stops(delivery: Delivery) {
    let service = says(SENTENCE);
    let mut request = request(SpeechToTextOptions::default(), delivery);
    let stop = StopToken::new();
    stop.stop("the person left");
    request.call.stop = stop;
    let mut stream = listener(&service, MODEL).listen(request);
    let error = run(stream.try_next()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(service.sent().is_empty());
}

#[test]
fn get_text_async_cancelled_throws() {
    assert_stops(Delivery::Whole);
}

#[test]
fn get_streaming_text_async_cancelled_throws() {
    assert_stops(Delivery::Streamed);
}

/// The service gives a whole answer although the request asks for events.
#[test]
fn get_streaming_text_async_basic_request_response() {
    for (speech, text) in LANGUAGES {
        let service = says(SENTENCE);
        let updates = updates(&service, MODEL, languages(Some(speech), text));
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].text(), SENTENCE);
        assert!(updates[0].raw.get::<RawJson>().is_some());
        assert_eq!(service.paths(), ["POST audio/transcriptions"]);
        let expected = pairs(&[("language", speech), ("model", MODEL), ("stream", "true")]);
        assert_eq!(fields(&service.sent()[0]), expected);
    }
}

#[test]
fn get_streaming_text_async_basic_translate_request_response() {
    let service = says(SENTENCE);
    let updates = updates(&service, MODEL, languages(Some("pt"), Some("en")));
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].text(), SENTENCE);
    assert!(updates[0].raw.get::<RawJson>().is_some());
    assert_eq!(service.paths(), ["POST audio/translations"]);
    // The API has no field for the language of the speech.
    assert_eq!(fields(&service.sent()[0]), pairs(&[("model", MODEL)]));
}

/// The open options are the options of the service, and they win.
fn extra(mut options: SpeechToTextOptions, extra: Value) -> SpeechToTextRequest {
    let Value::Object(extra) = extra else {
        panic!("open options are an object");
    };
    options.extra = extra;
    request(options, Delivery::Whole)
}

#[test]
fn get_text_async_transcription_strongly_typed_options_all_sent() {
    let service = says(SENTENCE);
    let request = extra(
        languages(Some("en"), None),
        json!({
            "prompt": "Hide any bad words with ",
            "language": "pt",
            "temperature": 0.5,
            "timestamp_granularities": ["word", "segment"],
            "response_format": "vtt",
        }),
    );
    run(listener(&service, MODEL).listen(request).finish()).unwrap();
    let expected = pairs(&[
        ("language", "pt"),
        ("model", MODEL),
        ("prompt", "Hide any bad words with "),
        ("response_format", "vtt"),
        ("temperature", "0.5"),
        ("timestamp_granularities[]", "segment"),
        ("timestamp_granularities[]", "word"),
    ]);
    assert_eq!(fields(&service.sent()[0]), expected);
}

/// .NET leaves out the temperature. The service knows it, so an open option with this name arrives there.
#[test]
fn get_text_async_translation_strongly_typed_options_all_sent() {
    let service = says(SENTENCE);
    let request = extra(
        languages(None, Some("pt")),
        json!({"prompt": "Hide any bad words with ", "response_format": "vtt"}),
    );
    run(listener(&service, MODEL).listen(request).finish()).unwrap();
    assert_eq!(service.paths(), ["POST audio/translations"]);
    let expected = pairs(&[
        ("model", MODEL),
        ("prompt", "Hide any bad words with "),
        ("response_format", "vtt"),
    ]);
    assert_eq!(fields(&service.sent()[0]), expected);
}

#[test]
fn get_streaming_text_async_segment_updates_surface_timing_metadata() {
    let events = concat!(
        r#"data: {"type":"transcript.text.delta","delta":"Hello world."}"#,
        "\n\n",
        r#"data: {"type":"transcript.text.segment","id":"seg_001","start":0.0,"end":2.5,"text":"Hello world.","speaker":"speaker_0"}"#,
        "\n\n",
        r#"data: {"type":"transcript.text.done","text":"Hello world.","usage":{"type":"tokens","input_tokens":43,"input_token_details":{"text_tokens":0,"audio_tokens":43},"output_tokens":13,"total_tokens":56}}"#,
        "\n\ndata: [DONE]\n\n",
    );
    let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, events));
    let model = "gpt-4o-mini-transcribe";
    let updates = updates(&service, model, SpeechToTextOptions::default());
    let expected = pairs(&[("model", model), ("stream", "true")]);
    assert_eq!(fields(&service.sent()[0]), expected);
    let [delta, segment, done] = updates.as_slice() else {
        panic!("{updates:?}");
    };
    assert_eq!(delta.kind, SpeechUpdateKind::UPDATING);
    assert_eq!(delta.text(), "Hello world.");
    // The text came already.
    assert_eq!(segment.kind, SpeechUpdateKind::UPDATING);
    assert_eq!(segment.start, Some(Duration::ZERO));
    assert_eq!(segment.end, Some(Duration::from_millis(2500)));
    assert_eq!(segment.text(), "");
    let raw: Value = segment.raw.get::<RawJson>().unwrap().read().unwrap();
    assert_eq!(raw["id"], "seg_001");
    assert_eq!(raw["speaker"], "speaker_0");
    assert_eq!(raw["text"], "Hello world.");
    assert_eq!(done.kind, SpeechUpdateKind::SESSION_CLOSE);
    let [content] = done.contents.as_slice() else {
        panic!("{done:?}");
    };
    let ContentKind::Usage(usage) = &content.kind else {
        panic!("{content:?}");
    };
    let usage = &usage.usage_details;
    let counts = [
        (UsageDetails::INPUT, 43),
        (UsageDetails::OUTPUT, 13),
        (UsageDetails::TOTAL, 56),
        ("prompt/audio_tokens", 43),
        ("prompt/text_tokens", 0),
    ];
    for (name, count) in counts {
        assert_eq!(usage.get(name), Some(count), "{name}");
    }
}

const FORMATS: [(&[u8], &str); 7] = [
    (b"RIFF\0\0\0\0WAVE", "audio.wav"),
    (b"ID3\x04\0\0\0\0\0\0\0\0", "audio.mp3"),
    (b"\xff\xfb\x90\0\0\0\0\0\0\0\0\0", "audio.mp3"),
    (b"\x1a\x45\xdf\xa3\x01\0\0\0\0\0\0\0", "audio.webm"),
    (b"\0\0\0 ftypM4A ", "audio.m4a"),
    (b"OggS\0\x02\0\0\0\0\0\0", "audio.ogg"),
    (
        b"\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c",
        "audio.mp3",
    ),
];

fn assert_finds_format(delivery: Delivery) {
    for (bytes, name) in FORMATS {
        let service = says("Hello.");
        let request = SpeechToTextRequest::new(FileData::new(bytes)).with_delivery(delivery);
        let response = run(listener(&service, MODEL).listen(request).finish()).unwrap();
        assert_eq!(response.text(), "Hello.");
        let files = sent_files(&service.sent()[0]);
        assert_eq!(files[0].name, "file");
        assert_eq!(files[0].file_name.as_deref(), Some(name));
        assert_eq!(files[0].bytes, bytes);
    }
}

#[test]
fn get_text_async_detects_audio_format_from_magic_bytes() {
    assert_finds_format(Delivery::Whole);
}

#[test]
fn get_streaming_text_async_detects_audio_format_from_magic_bytes() {
    assert_finds_format(Delivery::Streamed);
}

//! Images, speech, files and vector stores: what the tests of .NET do not say.

use std::time::Duration;

use agent_framework_core::Delivery;
use agent_framework_core::types::{Content, ErrorKind, JsonMap, UsageDetails};
use agent_framework_media::FileData;
use agent_framework_media::files::{FileClient as _, FileOptions};
use agent_framework_media::image::{
    ImageFormat, ImageGenerator as _, ImageOptions, ImageRequest, ImageSize,
};
use agent_framework_media::speech::{
    SpeechToTextClient as _, SpeechToTextOptions, SpeechToTextRequest, SpeechToTextUpdate,
    TextToSpeechClient as _, TextToSpeechRequest,
};
use agent_framework_openai::client::Environment;
use agent_framework_openai::media::{OpenAiFileClient, OpenAiImageGenerator};
use agent_framework_openai::response::{Interrupted, ServiceError};
use agent_framework_testkit::{FakeTransport, HttpReply};
use futures_util::{StreamExt as _, TryStreamExt as _};
use http::StatusCode;
use http::header::ACCEPT;
use serde_json::{Value, json};

use crate::media::{all, fields, files, form, images, listener, sent_files, speaker};
use crate::requests::run;

fn object(value: Value) -> JsonMap {
    let Value::Object(fields) = value else {
        panic!("not an object: {value}");
    };
    fields
}

fn json(body: Value) -> HttpReply {
    HttpReply::json(&body)
}

#[test]
fn an_image_has_its_format_and_its_counts() {
    let service = FakeTransport::new().reply(json(json!({
        "created": 1,
        "output_format": "webp",
        "data": [{"b64_json": "AQID", "revised_prompt": "A tall lighthouse"}],
        "usage": {
            "input_tokens": 10, "output_tokens": 20, "total_tokens": 30,
            "input_tokens_details": {"text_tokens": 4, "image_tokens": 6},
        },
    })));
    let mut request = ImageRequest::new("A lighthouse");
    request.options = ImageOptions {
        count: Some(1),
        size: Some(ImageSize::new(1024, 1536)),
        media_type: Some("image/webp".into()),
        extra: object(json!({"quality": "high", "timeout": 5, "extra_headers": {"x-team": "a"}})),
        ..ImageOptions::default()
    };
    let response = run(images(&service).generate(request)).unwrap();
    let body = json!({
        "model": "gpt-image-1", "prompt": "A lighthouse", "n": 1, "size": "1024x1536",
        "output_format": "webp", "quality": "high",
    });
    assert_eq!(service.bodies(), [body]);
    let sent = &service.sent()[0];
    assert_eq!(sent.path, "images/generations");
    assert_eq!(sent.headers["x-team"], "a");
    assert_eq!(sent.call.idle_timeout, Some(Duration::from_secs(5)));
    let [image] = response.contents.as_slice() else {
        panic!("{response:?}");
    };
    assert_eq!(image.media_type(), Some("image/webp"));
    assert_eq!(image.bytes().unwrap().unwrap(), [1, 2, 3]);
    assert_eq!(
        image.additional_properties["revised_prompt"],
        "A tall lighthouse"
    );
    let usage = response.usage_details.unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(10));
    assert_eq!(usage.get("prompt/image_tokens"), Some(6));
}

#[test]
fn an_image_can_be_an_address() {
    let answer = json!({"data": [{"url": "https://images.example/1.png"}]});
    let service = FakeTransport::new().reply(json(answer));
    let mut request = ImageRequest::new("A lighthouse");
    request.options.format = Some(ImageFormat::Uri);
    let response = run(images(&service).generate(request)).unwrap();
    assert_eq!(service.bodies()[0]["response_format"], "url");
    assert_eq!(response.contents.len(), 1);
    let image = response.contents[0].as_media().unwrap();
    assert_eq!(image.uri, "https://images.example/1.png");
}

#[test]
fn originals_go_out_as_a_form() {
    let answer = json!({"data": [{"b64_json": "AQID"}]});
    for (count, name) in [(1, "image"), (2, "image[]")] {
        let service = FakeTransport::new().reply(json(answer.clone()));
        let mut request = ImageRequest::new("Make it red");
        request.originals = vec![Content::data(b"\x89PNG", "image/png"); count];
        run(images(&service).generate(request)).unwrap();
        let sent = &service.sent()[0];
        assert_eq!(sent.path, "images/edits");
        let text = |name: &str, text: &str| (name.to_owned(), text.to_owned());
        let expected = [text("model", "gpt-image-1"), text("prompt", "Make it red")];
        assert_eq!(fields(sent), expected);
        let files = sent_files(sent);
        assert_eq!(files.len(), count);
        for file in files {
            assert_eq!(file.name, name);
            assert_eq!(file.file_name.as_deref(), Some("image.png"));
            assert_eq!(file.media_type.as_deref(), Some("image/png"));
        }
    }
}

/// An address would arrive as a file with nothing inside, so the client says it before.
#[test]
fn an_original_needs_its_bytes() {
    let service = FakeTransport::new();
    let mut request = ImageRequest::new("Make it red");
    let address = Content::uri("https://images.example/1.png", Some("image/png"));
    request.originals = vec![address.unwrap()];
    let error = run(images(&service).generate(request)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(service.sent().is_empty());
}

#[test]
fn azure_names_the_deployment_in_the_path() {
    let service = FakeTransport::new().reply(json(json!({"data": [{"b64_json": "AQID"}]})));
    let transport = service.clone();
    let builder = OpenAiImageGenerator::builder().environment(Environment::empty());
    let builder = builder.azure_endpoint("https://my.example").api_key("key");
    let builder = builder.connect_with(move |_| Ok(transport.clone()));
    let client = builder.model("my pictures").build().unwrap();
    run(client.generate(ImageRequest::new("A lighthouse"))).unwrap();
    let path = "POST deployments/my%20pictures/images/generations?api-version=2025-04-01-preview";
    assert_eq!(service.paths(), [path]);
}

#[test]
fn an_error_says_what_the_client_did() {
    let body = json!({"error": {"message": "No such model", "code": "model_not_found"}});
    let statuses = [
        (StatusCode::UNAUTHORIZED, ErrorKind::IntegrationInvalidAuth),
        (StatusCode::NOT_FOUND, ErrorKind::IntegrationInvalidRequest),
        (StatusCode::TOO_MANY_REQUESTS, ErrorKind::Integration),
        (StatusCode::BAD_GATEWAY, ErrorKind::Integration),
    ];
    for (status, kind) in statuses {
        let service = FakeTransport::new().reply(HttpReply::status(status, body.to_string()));
        let request = ImageRequest::new("A lighthouse");
        let error = run(images(&service).generate(request)).unwrap_err();
        assert_eq!(error.kind(), kind, "{status}");
        assert!(error.message().contains("make the images"), "{error}");
        let cause = error.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(cause.status, Some(status));
    }
    let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, "<html>"));
    let request = ImageRequest::new("A lighthouse");
    let error = run(images(&service).generate(request)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}

fn speech(name: Option<&str>) -> SpeechToTextRequest {
    let audio = FileData::new([1, 2].as_slice());
    let audio = match name {
        Some(name) => audio.with_name(name),
        None => audio,
    };
    SpeechToTextRequest::new(audio).with_delivery(Delivery::Streamed)
}

fn delta(text: &str) -> String {
    let event = json!({"type": "transcript.text.delta", "delta": text});
    format!("data: {event}\n\n")
}

#[test]
fn a_text_that_was_cut_is_an_error() {
    let body = delta("Hello ");
    let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, body));
    let mut stream = listener(&service, "gpt-4o-transcribe").listen(speech(None));
    let first: SpeechToTextUpdate = run(stream.try_next()).unwrap().unwrap();
    assert_eq!(first.text(), "Hello ");
    let error = run(stream.try_next()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert_eq!(error.detail::<Interrupted>().unwrap().events, 1);
    assert!(error.message().contains("write down the speech"), "{error}");
}

#[test]
fn an_error_can_come_in_the_middle_of_a_text() {
    let event = json!({"type": "error", "error": {"message": "overloaded", "code": "busy"}});
    let body = format!("{}data: {event}\n\n", delta("Hello "));
    let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, body));
    let stream = listener(&service, "gpt-4o-transcribe").listen(speech(None));
    let error = run(stream.finish()).unwrap_err();
    let cause = error.downcast_ref::<ServiceError>().unwrap();
    assert_eq!(cause.code.as_deref(), Some("busy"));
}

/// The last event repeats the whole text. The reader must not see it twice.
#[test]
fn the_whole_text_is_there_once() {
    let done = json!({"type": "transcript.text.done", "text": "Hello world."});
    let done = format!("data: {done}\n\n");
    let parts = format!("{}{}{done}", delta("Hello "), delta("world."));
    for body in [parts, done] {
        let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, body));
        let stream = listener(&service, "gpt-4o-transcribe").listen(speech(None));
        assert_eq!(run(stream.finish()).unwrap().text(), "Hello world.");
        assert_eq!(service.sent()[0].headers[ACCEPT], "text/event-stream");
    }
}

#[test]
fn a_whole_text_keeps_its_times() {
    let answer = json!({
        "text": "Hello world.", "language": "english", "duration": 2.5,
        "segments": [{"id": 0, "start": 0.5, "end": 1.0}, {"id": 1, "start": 1.0, "end": 2.5}],
    });
    let service = FakeTransport::new().reply(json(answer));
    let request = speech(None).with_delivery(Delivery::Whole);
    let response = run(listener(&service, "whisper-1").listen(request).finish()).unwrap();
    assert_eq!(response.start, Some(Duration::from_millis(500)));
    assert_eq!(response.end, Some(Duration::from_millis(2500)));
    assert_eq!(response.additional_properties["language"], "english");
    assert_eq!(service.sent()[0].headers[ACCEPT], "application/json");
}

#[test]
fn subtitles_are_the_text() {
    let subtitles = "WEBVTT\n\n00:00.000 --> 00:01.000\nHello\n";
    let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, subtitles));
    let options = SpeechToTextOptions {
        extra: object(json!({"response_format": "vtt"})),
        ..SpeechToTextOptions::default()
    };
    let request = speech(None)
        .with_delivery(Delivery::Whole)
        .with_options(options);
    let response = run(listener(&service, "whisper-1").listen(request).finish()).unwrap();
    assert_eq!(response.text(), subtitles);
    // Without this format, the page of a gateway is no text.
    let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, "<html>"));
    let request = speech(None).with_delivery(Delivery::Whole);
    let error = run(listener(&service, "whisper-1").listen(request).finish()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}

/// A name can come from a person who wants to write another field.
#[test]
fn a_file_name_stays_inside_of_its_field() {
    let name = "a.wav\"\r\nContent-Type: text/html\r\n\r\nx\r\n--b\u{e9}";
    let service = FakeTransport::new().reply(json(json!({"text": "Hello"})));
    let stream = listener(&service, "gpt-4o-transcribe").listen(speech(Some(name)));
    run(stream.finish()).unwrap();
    let parts = form(&service.sent()[0]);
    assert_eq!(parts.len(), 3);
    let file = parts.iter().find(|part| part.file_name.is_some()).unwrap();
    let escaped = "a.wav%22%0D%0AContent-Type: text/html%0D%0A%0D%0Ax%0D%0A--b\u{e9}";
    assert_eq!(file.file_name.as_deref(), Some(escaped));
    assert_eq!(file.bytes, [1, 2]);
}

#[test]
fn a_sound_in_parts_is_one_sound() {
    let events = concat!(
        ": wait\n\n",
        "data: {\"type\":\"speech.audio.delta\",\"audio\":\"AQI=\"}\n\n",
        "data: {\"type\":\"speech.audio.delta\",\"audio\":\"AwQ=\"}\n\n",
        "data: {\"type\":\"speech.audio.done\"}\n\n",
    );
    let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, events));
    let request = TextToSpeechRequest::new("Hello").with_delivery(Delivery::Streamed);
    let response = run(speaker(&service, "gpt-4o-mini-tts").speak(request).finish()).unwrap();
    assert_eq!(response.bytes().unwrap(), [1, 2, 3, 4]);
}

fn page(ids: &[&str], more: bool) -> HttpReply {
    let data: Vec<_> = ids
        .iter()
        .map(|id| json!({"id": id, "filename": id}))
        .collect();
    json(json!({"data": data, "has_more": more, "last_id": ids.last()}))
}

fn ids(service: &FakeTransport, options: FileOptions) -> Vec<String> {
    let list = run(all(files(service).list(options))).unwrap();
    list.into_iter().map(|file| file.id).collect()
}

#[test]
fn a_list_reads_all_its_pages() {
    let service = FakeTransport::new()
        .reply(page(&["a", "b"], true))
        .reply(page(&["c"], false));
    assert_eq!(ids(&service, FileOptions::default()), ["a", "b", "c"]);
    assert_eq!(service.paths(), ["GET files", "GET files?after=b"]);
}

/// The second page is not needed, so it is not asked for.
#[test]
fn a_reader_that_stops_asks_for_no_more_pages() {
    let service = FakeTransport::new().otherwise(page(&["a", "b"], true));
    let first = run(files(&service).list(FileOptions::default()).next());
    assert_eq!(first.unwrap().unwrap().id, "a");
    assert_eq!(service.sent().len(), 1);
}

#[test]
fn a_service_that_repeats_a_page_is_an_error() {
    let circle = FakeTransport::new()
        .reply(page(&["a"], true))
        .reply(page(&["b"], true))
        .otherwise(page(&["a"], true));
    let same = FakeTransport::new().otherwise(page(&["a"], true));
    for (service, good, sent) in [(same, vec!["a"], 2), (circle, vec!["a", "b"], 3)] {
        let list = files(&service).list(FileOptions::default());
        let mut found: Vec<_> = run(list.collect());
        let error = found.pop().unwrap().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        let found = found.into_iter().map(|file| file.unwrap().id);
        assert_eq!(found.collect::<Vec<_>>(), good);
        assert_eq!(service.sent().len(), sent);
    }
}

/// An id can come from a model. It must not lead to another address.
#[test]
fn an_id_is_one_part_of_the_path() {
    let service = FakeTransport::new().otherwise(json(json!({})));
    run(files(&service).find("../models?x=1#", FileOptions::default())).unwrap();
    assert_eq!(service.paths(), ["GET files/..%2Fmodels%3Fx%3D1%23"]);
    let error = run(files(&service).find("..", FileOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let error = run(files(&service).delete("a", FileOptions::in_scope(".."))).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(service.sent().len(), 1);
}

/// A large file can come for minutes after the answer began.
#[test]
fn a_stop_ends_a_download() {
    let service = FakeTransport::new()
        .reply(json(json!({"id": "a", "filename": "a.txt"})))
        .reply(HttpReply::status(StatusCode::OK, "the bytes"));
    let options = FileOptions::default();
    let stop = options.call.stop.clone();
    let error = run(async {
        let download = files(&service).download("a", options).await.unwrap();
        stop.stop("the person left");
        download.read(100).await
    });
    assert_eq!(error.unwrap_err().kind(), ErrorKind::Cancelled);
}

#[test]
fn the_file_client_needs_no_model() {
    let builder = OpenAiFileClient::builder().environment(Environment::empty());
    let client = builder.api_key("secret-key").build().unwrap();
    assert_eq!(
        client.service().url.as_deref(),
        Some("https://api.openai.com/v1/")
    );
    assert!(!format!("{client:?}").contains("secret"));
    let builder = OpenAiFileClient::builder().environment(Environment::empty());
    let builder = builder.azure_endpoint("https://my.example").api_key("key");
    let client = builder.build().unwrap();
    assert_eq!(
        client.service().url.as_deref(),
        Some("https://my.example/openai/v1/")
    );
}

/// Some services say what went wrong with the status of a success.
#[test]
fn an_answer_without_an_image_is_an_error() {
    let failed = json!({"error": {"message": "The prompt is not allowed", "code": "blocked"}});
    for (answer, text) in [
        (failed, "The prompt is not allowed"),
        (json!({"data": []}), "no image"),
        (json!({"created": 1}), "no image"),
    ] {
        let service = FakeTransport::new().reply(json(answer));
        let request = ImageRequest::new("A lighthouse");
        let error = run(images(&service).generate(request)).unwrap_err();
        assert!(error.message().contains(text), "{error}");
    }
}

/// The last event has the whole text. A reader needs what it does not have yet, or the better one.
#[test]
fn the_end_of_a_text_completes_it() {
    let done = json!({"type": "transcript.text.done", "text": "Hello world."});
    let done = format!("data: {done}\n\n");
    for first in ["Hello ", "Hallo"] {
        let body = format!("{}{done}", delta(first));
        let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, body));
        let stream = listener(&service, "gpt-4o-transcribe").listen(speech(None));
        assert_eq!(run(stream.finish()).unwrap().text(), "Hello world.");
    }
}

/// A service can write a mark before its text that says how the letters are written.
#[test]
fn a_stream_can_begin_with_a_mark() {
    let done = json!({"type": "transcript.text.done", "text": "Hello"});
    let body = format!("\u{feff}{}data: {done}\n\n", delta("Hello"));
    let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, body));
    let stream = listener(&service, "gpt-4o-transcribe").listen(speech(None));
    let mut updates: Vec<SpeechToTextUpdate> = run(stream.try_collect()).unwrap();
    assert_eq!(updates.remove(0).text(), "Hello");
}

//! `SpeechToText/OpenTelemetrySpeechToTextClientTests.cs`

use agent_framework_core::Delivery;
use agent_framework_core::telemetry::names;
use agent_framework_core::types::Content;
use agent_framework_media::FileData;
use agent_framework_media::speech::{SpeechToTextOptions, SpeechToTextRequest, SpeechToTextUpdate};
use serde_json::json;

use crate::media::{Fake, broken, call, listener, usage};
use crate::support::{read, record};

fn request(is_streamed: bool) -> SpeechToTextRequest {
    let delivery = if is_streamed {
        Delivery::Streamed
    } else {
        Delivery::Whole
    };
    SpeechToTextRequest::new(FileData::default()).with_delivery(delivery)
}

#[tokio::test]
async fn expected_information_logged_async() {
    for (is_streamed, is_sensitive) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let (recording, telemetry) = record(is_sensitive);
        let mut last = SpeechToTextUpdate::new(" text.");
        last.contents.push(Content::usage(usage()));
        let parts = if is_streamed {
            vec!["This is", " the recognized"]
        } else {
            vec!["This is the recognized"]
        };
        let parts = parts.into_iter().map(SpeechToTextUpdate::new).chain([last]);
        let extra = json!({"service_tier": "value1", "SomethingElse": "value2"});
        let request = SpeechToTextRequest {
            call: call(&telemetry),
            ..request(is_streamed).with_options(SpeechToTextOptions {
                model: Some("mycoolspeechmodel".to_owned()),
                extra: extra.as_object().unwrap().clone(),
                ..SpeechToTextOptions::default()
            })
        };
        let client = listener(Fake::new(parts.map(Ok)));
        read(client.listen(request)).await.unwrap();

        let span = recording.span("generate_content mycoolspeechmodel");
        let get = |name| span.get(name).unwrap();
        assert_eq!(get(names::SERVER_ADDRESS), "localhost");
        assert_eq!(get(names::SERVER_PORT), "12345");
        assert_eq!(get(names::PROVIDER_NAME), "testservice");
        assert_eq!(get(names::REQUEST_MODEL), "mycoolspeechmodel");
        assert_eq!(get("gen_ai.output.type"), "text");
        assert_eq!(get(names::INPUT_TOKENS), "10");
        assert_eq!(get(names::OUTPUT_TOKENS), "20");
        assert_eq!(span.get(names::STREAM).is_some(), is_streamed);
        let first = span.get(names::TIME_TO_FIRST_CHUNK);
        assert_eq!(first.is_some(), is_streamed);
        let shown = span.json("agent_framework.request.additional_properties");
        assert_eq!(shown, is_sensitive.then_some(extra));
        let words = json!({"type": "text", "content": "This is the recognized text."});
        let output = json!([{"role": "assistant", "parts": [words]}]);
        assert_eq!(
            span.json(names::OUTPUT_MESSAGES),
            is_sensitive.then_some(output)
        );
    }
}

#[tokio::test]
async fn exception_logged_async() {
    for is_streamed in [false, true] {
        let (recording, telemetry) = record(true);
        let request = SpeechToTextRequest {
            call: call(&telemetry),
            ..request(is_streamed)
        };
        let client = listener(Fake::new([Err(broken("test exception message"))]));
        read(client.listen(request)).await.unwrap_err();
        let span = recording.span("generate_content amazingmodel");
        assert!(span.is_error());
        assert_eq!(span.get(names::ERROR_TYPE).as_deref(), Some("ChatClient"));
    }
}

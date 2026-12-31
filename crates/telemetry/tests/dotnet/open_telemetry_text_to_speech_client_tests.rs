//! `TextToSpeech/OpenTelemetryTextToSpeechClientTests.cs`

use agent_framework_core::Delivery;
use agent_framework_core::telemetry::names;
use agent_framework_core::types::Content;
use agent_framework_media::speech::{TextToSpeechOptions, TextToSpeechRequest, TextToSpeechUpdate};
use serde_json::json;

use crate::media::{Fake, broken, call, speaker, usage};
use crate::support::{read, record};

fn request(is_streamed: bool) -> TextToSpeechRequest {
    let delivery = if is_streamed {
        Delivery::Streamed
    } else {
        Delivery::Whole
    };
    TextToSpeechRequest::new("Hello, world!").with_delivery(delivery)
}

#[tokio::test]
async fn expected_information_logged_async() {
    for (is_streamed, is_sensitive) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let (recording, telemetry) = record(is_sensitive);
        let sound = Content::data([1, 2, 3], "audio/mpeg");
        let parts = [
            TextToSpeechUpdate::new(vec![sound.clone()]),
            TextToSpeechUpdate::new(vec![sound, Content::usage(usage())]),
        ];
        let extra = json!({"service_tier": "value1", "SomethingElse": "value2"});
        let request = TextToSpeechRequest {
            call: call(&telemetry),
            ..request(is_streamed).with_options(TextToSpeechOptions {
                model: Some("mycoolttsmodel".to_owned()),
                extra: extra.as_object().unwrap().clone(),
                ..TextToSpeechOptions::default()
            })
        };
        let client = speaker(Fake::new(parts.map(Ok)));
        read(client.speak(request)).await.unwrap();

        let span = recording.span("generate_content mycoolttsmodel");
        let get = |name| span.get(name).unwrap();
        assert_eq!(get(names::SERVER_ADDRESS), "localhost");
        assert_eq!(get(names::SERVER_PORT), "12345");
        assert_eq!(get(names::PROVIDER_NAME), "testservice");
        assert_eq!(get(names::REQUEST_MODEL), "mycoolttsmodel");
        assert_eq!(get("gen_ai.output.type"), "speech");
        assert_eq!(get(names::INPUT_TOKENS), "10");
        assert_eq!(get(names::OUTPUT_TOKENS), "20");
        let shown = span.json("agent_framework.request.additional_properties");
        assert_eq!(shown, is_sensitive.then_some(extra));
        // The sound is too long for a span.
        assert_eq!(span.get(names::OUTPUT_MESSAGES), None);
    }
}

#[tokio::test]
async fn exception_logged_async() {
    for is_streamed in [false, true] {
        let (recording, telemetry) = record(true);
        let request = TextToSpeechRequest {
            call: call(&telemetry),
            ..request(is_streamed)
        };
        let client = speaker(Fake::new([Err(broken("test exception message"))]));
        read(client.speak(request)).await.unwrap_err();
        let span = recording.span("generate_content amazingmodel");
        assert!(span.is_error());
        assert_eq!(span.get(names::ERROR_TYPE).as_deref(), Some("ChatClient"));
    }
}

//! `Image/OpenTelemetryImageGeneratorTests.cs`

use agent_framework_core::telemetry::names;
use agent_framework_core::types::Content;
use agent_framework_media::image::{ImageOptions, ImageRequest, ImageResponse, ImageSize};
use serde_json::json;

use crate::media::{Fake, broken, call, images, usage};
use crate::support::record;

/// The open options are one attribute with JSON, because a span of `tracing` knows its names before.
#[tokio::test]
async fn expected_information_logged_async() {
    for is_sensitive in [false, true] {
        let (recording, telemetry) = record(is_sensitive);
        let answer = ImageResponse {
            contents: vec![
                Content::uri("http://example/output.png", Some("image/png")).unwrap(),
                Content::data([1, 2, 3, 4], "image/png"),
            ],
            usage_details: Some(usage()),
            ..ImageResponse::default()
        };
        let mut options = ImageOptions {
            model: Some("mycoolimagemodel".to_owned()),
            count: Some(2),
            size: Some(ImageSize::new(1024, 768)),
            media_type: Some("image/jpeg".to_owned()),
            ..ImageOptions::default()
        };
        let extra = json!({"service_tier": "value1", "extra_headers": {"key": "secret"}});
        options.extra = extra.as_object().unwrap().clone();
        let original = Content::uri("http://example/input.png", Some("image/png")).unwrap();
        let request = ImageRequest {
            call: call(&telemetry),
            ..ImageRequest::new("This is the input prompt.")
                .with_original(original)
                .with_options(options)
        };
        let generator = images(Fake::new([Ok(answer)]));
        generator.generate(request).await.unwrap();

        let span = recording.span("generate_content mycoolimagemodel");
        let get = |name| span.get(name).unwrap();
        assert_eq!(get(names::SERVER_ADDRESS), "localhost");
        assert_eq!(get(names::SERVER_PORT), "12345");
        assert_eq!(get(names::OPERATION), "generate_content");
        assert_eq!(get(names::PROVIDER_NAME), "testservice");
        assert_eq!(get(names::REQUEST_MODEL), "mycoolimagemodel");
        assert_eq!(get(names::CHOICE_COUNT), "2");
        assert_eq!(get("gen_ai.request.image.width"), "1024");
        assert_eq!(get("gen_ai.request.image.height"), "768");
        assert_eq!(get("gen_ai.output.type"), "image");
        assert_eq!(get(names::INPUT_TOKENS), "10");
        assert_eq!(get(names::OUTPUT_TOKENS), "20");
        let extra = span.json("agent_framework.request.additional_properties");
        let shown = json!({"service_tier": "value1"});
        assert_eq!(extra, is_sensitive.then_some(shown));
        let link =
            |uri| json!({"type": "uri", "uri": uri, "mime_type": "image/png", "modality": "image"});
        let input = json!([{"role": "user", "parts": [
            {"type": "text", "content": "This is the input prompt."},
            link("http://example/input.png"),
        ]}]);
        let output = json!([{"role": "assistant", "parts": [
            link("http://example/output.png"),
            {"type": "blob", "content": "AQIDBA==", "mime_type": "image/png", "modality": "image"},
        ]}]);
        assert_eq!(
            span.json(names::INPUT_MESSAGES),
            is_sensitive.then_some(input)
        );
        assert_eq!(
            span.json(names::OUTPUT_MESSAGES),
            is_sensitive.then_some(output)
        );
        assert!(!recording.everything().contains("secret"));
    }
}

#[tokio::test]
async fn exception_logged_async() {
    for is_sensitive in [false, true] {
        let (recording, telemetry) = record(is_sensitive);
        let request = ImageRequest {
            call: call(&telemetry),
            ..ImageRequest::new("a cat")
        };
        let generator = images(Fake::new([Err(broken("test exception message"))]));
        generator.generate(request).await.unwrap_err();
        let span = recording.span("generate_content amazingmodel");
        assert!(span.is_error());
        assert_eq!(span.get(names::ERROR_TYPE).as_deref(), Some("ChatClient"));
        // The text of an error can be private.
        let told = recording.everything();
        assert_eq!(told.contains("test exception message"), is_sensitive);
    }
}

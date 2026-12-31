use agent_framework_core::telemetry::metrics::{Amount, OPERATION_DURATION, TOKEN_USAGE};
use agent_framework_core::telemetry::names;
use agent_framework_testkit::Recorder;
use agent_framework_types::{Error, ErrorKind, UsageDetails};
use agent_framework_vectors::embedding::{
    EmbeddingClientExt, EmbeddingClientInfo, EmbeddingLayers, EmbeddingOptions, Embeddings,
};
use serde_json::json;

use crate::support::embedder::Embedder;

fn info() -> EmbeddingClientInfo {
    let url = "http://user:secret@localhost:12345/something?key=secret";
    EmbeddingClientInfo::new("testservice").url(url)
}

/// .NET writes each additional property as its own value. Here they are two JSON values, because a span has a fixed list of names.
#[tokio::test]
async fn expected_information_logged_async() {
    let cases = [
        (None, false),
        (Some("replacementmodel"), false),
        (Some("replacementmodel"), true),
    ];
    for (model, is_sensitive) in cases {
        let recording = Recorder::start();
        let switch = if is_sensitive { "true" } else { "false" };
        let telemetry = recording.telemetry(&[("ENABLE_SENSITIVE_DATA", switch)]);
        let client = Embedder::new(|_, _| async {
            tokio::task::yield_now().await;
            let usage = UsageDetails::new().with(UsageDetails::INPUT, 10);
            let mut embeddings: Embeddings = [[1.0_f32, 2.0, 3.0]].into_iter().collect();
            let properties = &mut embeddings.additional_properties;
            properties.insert("system_fingerprint".to_owned(), json!("abcdefgh"));
            Ok(embeddings.with_usage(usage))
        });
        let info = info()
            .default_model("defaultmodel")
            .default_dimensions(1234);
        let client = client.with_info(info).layers();
        let client = client.traced_with(telemetry.unwrap()).build();
        let mut options = EmbeddingOptions::new().with("service_tier", "value1");
        options.model = model.map(str::to_owned);
        client.embed_vector("hello", &options).await.unwrap();

        assert_eq!(recording.spans().len(), 1);
        let model = model.unwrap_or("defaultmodel");
        let span = recording.span(&format!("embeddings {model}"));
        for (name, value) in [
            (names::SERVER_ADDRESS, "localhost"),
            (names::SERVER_PORT, "12345"),
            (names::OPERATION, "embeddings"),
            (names::PROVIDER_NAME, "testservice"),
            (names::REQUEST_MODEL, model),
            (names::DIMENSION_COUNT, "1234"),
            (names::INPUT_TOKENS, "10"),
        ] {
            assert_eq!(span.get(name).as_deref(), Some(value), "{name}");
        }
        let shown = |value| is_sensitive.then_some(value);
        assert_eq!(
            span.json(names::REQUEST_PROPERTIES),
            shown(json!({"service_tier": "value1"}))
        );
        assert_eq!(
            span.json(names::RESPONSE_PROPERTIES),
            shown(json!({"system_fingerprint": "abcdefgh"}))
        );
        assert_eq!(recording.measured(&OPERATION_DURATION).len(), 1);
        let tokens = recording.measured(&TOKEN_USAGE);
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].amount, Amount::Tokens(10));
        let everything = recording.everything();
        assert!(!everything.contains("hello") && !everything.contains("secret"));
    }
}

/// The text of the error is only there with the switch for private data.
#[tokio::test]
async fn exception_logged_async() {
    for is_sensitive in [false, true] {
        let recording = Recorder::start();
        let switch = if is_sensitive { "true" } else { "false" };
        let telemetry = recording.telemetry(&[("ENABLE_SENSITIVE_DATA", switch)]);
        let failing = Embedder::new(|_, _| async {
            Err(Error::new(ErrorKind::Integration, "test exception message"))
        });
        let client = failing.with_info(info().default_model("testmodel"));
        let client = client.layers().traced_with(telemetry.unwrap()).build();
        let error = client.embed_one("hello", &EmbeddingOptions::new()).await;
        assert_eq!(error.unwrap_err().message(), "test exception message");

        let span = recording.span("embeddings testmodel");
        assert!(span.is_error());
        assert_eq!(span.get(names::ERROR_TYPE).as_deref(), Some("Integration"));
        assert_eq!(recording.lines().len(), usize::from(is_sensitive));
        let everything = recording.everything();
        assert_eq!(everything.contains("test exception message"), is_sensitive);
    }
}

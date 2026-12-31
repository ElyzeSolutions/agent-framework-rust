use agent_framework_types::{Error, ErrorKind, UsageDetails};
use agent_framework_vectors::embedding::{
    EmbeddingClientExt, EmbeddingClientInfo, EmbeddingLayers, EmbeddingOptions, Embeddings,
    TelemetryContent,
};
use serde_json::{Value, json};
use tracing::Level;

use crate::support::embedder::Embedder;
use crate::support::logs::Logs;

fn info() -> EmbeddingClientInfo {
    EmbeddingClientInfo::new("testservice").url("http://localhost:12345/something")
}

/// .NET writes each additional property as its own value. Here they are two JSON values, because a span has a fixed list of names.
#[tokio::test]
async fn expected_information_logged_async() {
    let cases = [
        (None, TelemetryContent::Hidden),
        (Some("replacementmodel"), TelemetryContent::Hidden),
        (Some("replacementmodel"), TelemetryContent::Sensitive),
    ];
    for (model, content) in cases {
        let (logs, _guard) = Logs::start(Level::INFO);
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
        let client = client.with_info(info).layers().traced(content).build();
        let mut options = EmbeddingOptions::new().with("service_tier", "value1");
        options.model = model.map(str::to_owned);
        client.embed_vector("hello", &options).await.unwrap();

        let spans = logs.spans();
        let [span] = &spans[..] else {
            panic!("{spans:?}");
        };
        let model = model.unwrap_or("defaultmodel");
        let expected = [
            ("otel.name", format!("embeddings {model}").as_str()),
            ("server.address", "localhost"),
            ("server.port", "12345"),
            ("gen_ai.operation.name", "embeddings"),
            ("gen_ai.provider.name", "testservice"),
            ("gen_ai.request.model", model),
            ("gen_ai.embeddings.dimension.count", "1234"),
            ("gen_ai.usage.input_tokens", "10"),
        ]
        .map(|(name, value)| (name, value.to_owned()));
        for (name, value) in expected {
            assert_eq!(span.get(name), value, "{name}");
        }
        let duration: f64 = span
            .get("gen_ai.client.operation.duration")
            .parse()
            .unwrap();
        assert!(duration > 0.0);
        let request = span.get("agent_framework.request.additional_properties");
        let response = span.get("agent_framework.response.additional_properties");
        if content == TelemetryContent::Sensitive {
            let read = |text| serde_json::from_str::<Value>(text).unwrap();
            assert_eq!(read(request), json!({"service_tier": "value1"}));
            assert_eq!(read(response), json!({"system_fingerprint": "abcdefgh"}));
        } else {
            assert_eq!((request, response), ("", ""));
        }
        assert!(!format!("{spans:?}").contains("hello"));
    }
}

#[tokio::test]
async fn exception_logged_async() {
    let (logs, _guard) = Logs::start(Level::INFO);
    let failing = Embedder::new(|_, _| async {
        Err(Error::new(ErrorKind::Integration, "test exception message"))
    });
    let client = failing
        .with_info(info().default_model("testmodel"))
        .layers()
        .traced(TelemetryContent::Hidden)
        .build();
    let error = client.embed_one("hello", &EmbeddingOptions::new()).await;
    assert_eq!(error.unwrap_err().message(), "test exception message");

    let spans = logs.spans();
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].get("error.type"), "Integration");
    assert_eq!(spans[0].get("otel.status_code"), "ERROR");
    let events = logs.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].level, Level::WARN);
    assert_eq!(
        events[0].get("message"),
        "gen_ai.client.operation.exception"
    );
    assert!(events[0].get("error").contains("test exception message"));
}

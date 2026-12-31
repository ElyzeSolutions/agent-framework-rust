//! Requests for embeddings.

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings,
};
use agent_framework_core::telemetry::metrics::OPERATION_DURATION;
use agent_framework_core::telemetry::names;
use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use agent_framework_telemetry::ObservedEmbeddingClient;
use agent_framework_testkit::Recorder;

struct Failing;

impl EmbeddingClient for Failing {
    fn embed<'a>(
        &'a self,
        _inputs: &'a [Content],
        _options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(async { Err(Error::new(ErrorKind::InvalidValue, "embed boom")) })
    }

    fn info(&self) -> EmbeddingClientInfo {
        EmbeddingClientInfo::new("test").url("https://test.example.com")
    }
}

#[tokio::test]
async fn test_embedding_client_records_duration_on_error() {
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[]).unwrap();
    let client = ObservedEmbeddingClient::new(Failing).with_telemetry(telemetry);
    let mut options = EmbeddingOptions::new();
    options.model = Some("test-embed".to_owned());
    let error = client.embed(&[Content::text("hi")], &options).await;
    assert_eq!(error.unwrap_err().message(), "embed boom");

    let durations = recording.measured(&OPERATION_DURATION);
    assert_eq!(durations.len(), 1);
    let get = |name| durations[0].get(name);
    assert_eq!(get(names::ERROR_TYPE), Some("InvalidValue"));
    assert_eq!(get(names::REQUEST_MODEL), Some("test-embed"));
    assert_eq!(get(names::OPERATION), Some("embeddings"));
}

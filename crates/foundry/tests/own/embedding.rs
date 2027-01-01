//! Embeddings: the login of each address, the usage bit, hostile options and what `Debug` shows.

use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::ErrorKind;
use agent_framework_foundry::FoundryEmbeddingClient;
use http::StatusCode;
use serde_json::{Value, json};

use crate::embeddings::{MODELS, Scopes, alone, embed, embed_with, models, one};
use crate::foundry::{ENDPOINT, given, own};
use crate::requests::Service;

#[test]
fn each_address_has_its_scope() {
    let service = one();
    let scopes = Scopes::default();
    let builder = || alone(&service, &[]).0.model("m").credential(scopes.clone());
    embed(&builder().endpoint(MODELS).build().unwrap(), &["a"]).unwrap();
    let project = builder().project_endpoint(ENDPOINT).build().unwrap();
    embed(&project, &["a"]).unwrap();
    let expected = [
        "https://cognitiveservices.azure.com/.default",
        "https://ai.azure.com/.default",
    ];
    assert_eq!(scopes.all(), expected);
}

#[test]
fn a_credential_goes_before_a_key() {
    let service = one();
    let builder = alone(&service, &[("FOUNDRY_MODELS_API_KEY", "old-key")]).0;
    let builder = builder
        .model("m")
        .endpoint(MODELS)
        .credential(Scopes::default());
    embed(&builder.build().unwrap(), &["a"]).unwrap();
    assert_eq!(service.request().headers["authorization"], "Bearer secret");
}

#[test]
fn a_transport_needs_nothing_else() {
    let service = one();
    let builder = alone(&Service::new(), &[]).0.model("m");
    let client = builder.transport(service.clone()).build().unwrap();
    embed(&client, &["a"]).unwrap();
    assert_eq!(client.service_url(), "Unknown");
    assert_eq!(service.request().path, "embeddings");
    assert_eq!(service.request().headers.get("authorization"), None);
}

#[test]
fn a_project_with_a_transport_of_the_program_has_no_way_to_its_models() {
    let builder = FoundryEmbeddingClient::builder().model("m");
    let error = builder.project(given(&Service::new())).build().unwrap_err();
    assert!(
        error.message().contains("'transport' or an 'endpoint'"),
        "{error}"
    );
}

#[test]
fn a_request_counts_as_used_just_before_it_is_sent() {
    let (service, process) = (one(), FreshProcess::start());
    let project = own(&service).build().unwrap();
    let builder = FoundryEmbeddingClient::builder()
        .model("m")
        .project(project);
    let client = builder.build().unwrap();
    embed(&client, &[]).unwrap();
    assert_eq!(process.token(), None);
    embed(&client, &["a"]).unwrap();
    assert_eq!(process.token().as_deref(), Some("v1.8000000000000"));
    let headers = service.request().headers;
    let agent = headers["user-agent"].to_str().unwrap();
    assert!(agent.ends_with("(feat=v1.8000000000000)"), "{agent}");
}

#[test]
fn a_gateway_does_not_get_the_usage_token() {
    let service = one();
    let (builder, _) = alone(&service, &[]);
    let builder = builder.model("m").api_key("k");
    let client = builder.endpoint("https://gateway.example/foundry").build();
    embed(&client.unwrap(), &["a"]).unwrap();
    let headers = service.request().headers;
    let agent = headers["user-agent"].to_str().unwrap();
    assert!(!agent.contains("feat="), "{agent}");
}

#[test]
fn extra_parameters_cannot_replace_the_inputs() {
    let service = one();
    for more in [json!({"input": ["other"]}), json!("text"), json!([1])] {
        let options = EmbeddingOptions::new().with("extra_parameters", more);
        let error = embed_with(&models(&service), &["a"], &options).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
    assert_eq!(service.requests().len(), 0);
    let options = EmbeddingOptions::new().with("extra_parameters", Value::Null);
    embed_with(&models(&service), &["a"], &options).unwrap();
}

#[test]
fn an_address_that_nobody_can_use_is_an_error_without_its_secret() {
    for endpoint in [
        "no address",
        "/models",
        "test.services.ai.azure.com",
        "https://name:private@test.services.ai.azure.com",
        "https://test.inference.ai.azure.com/?sig=private",
    ] {
        let builder = alone(&Service::new(), &[]).0.model("m").api_key("k");
        let error = builder.endpoint(endpoint).build().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(!format!("{error:?}").contains("private"), "{error:?}");
    }
}

#[test]
fn the_name_of_a_host_can_have_large_letters() {
    let (builder, opened) = alone(&Service::new(), &[]);
    let builder = builder.model("m").api_key("k");
    builder
        .endpoint("https://Test.Services.AI.Azure.com")
        .build()
        .unwrap();
    assert_eq!(opened.all(), ["https://test.openai.azure.com/openai/v1/"]);
}

#[test]
fn a_refusal_has_its_kind_and_no_key() {
    let body = json!({"error": {"code": "401", "message": "no access"}});
    let service = Service::with(StatusCode::UNAUTHORIZED, &body);
    let client = models(&service);
    let error = embed(&client, &["a"]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidAuth);
    let shown = format!("{error:?} {client:?}");
    assert!(!shown.contains("test-key"), "{shown}");
}

/// An option can name another model. An answer without a model belongs to this one.
#[test]
fn the_vectors_name_the_model_that_made_them() {
    let data = json!([{"index": 0, "embedding": [0.5]}]);
    let service = Service::with(StatusCode::OK, &json!({"data": data}));
    let options = EmbeddingOptions::new().with("extra_parameters", json!({"model": "other"}));
    let found = embed_with(&models(&service), &["a"], &options).unwrap();
    assert_eq!(service.body()["model"], "other");
    assert_eq!(found.items[0].model.as_deref(), Some("other"));
}

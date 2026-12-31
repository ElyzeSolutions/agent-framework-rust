use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use agent_framework_bedrock::{AwsSession, BedrockEmbeddingClient, Builder};
use agent_framework_core::Environment;
use agent_framework_core::embedding::{
    EmbeddingClient as _, EmbeddingOptions, Embeddings, IntoInputs,
};
use agent_framework_core::types::{ErrorKind, Result, UsageDetails};
use serde_json::{Value, json};

use crate::service::{Service, in_time, ok};

const TITAN: &str = "amazon.titan-embed-text-v2:0";
const HOST: &str = "bedrock-runtime.us-west-2.amazonaws.com";

fn service() -> Service {
    Service::new(|request| {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let dimensions = body["dimensions"]
            .as_u64()
            .map_or(3, |it| it.try_into().unwrap());
        let vector = vec![0.1; dimensions];
        ok(json!({"embedding": vector, "inputTextTokenCount": 5}).to_string())
    })
}

fn builder() -> Builder<BedrockEmbeddingClient> {
    let builder = BedrockEmbeddingClient::builder().environment(Environment::empty());
    builder.model(TITAN)
}

fn client(service: &Service) -> BedrockEmbeddingClient {
    let builder = builder().region("us-west-2").transport(service.clone());
    builder.build().unwrap()
}

async fn embed(
    client: &BedrockEmbeddingClient,
    texts: Vec<&str>,
    options: EmbeddingOptions,
) -> Result<Embeddings> {
    in_time(client.embed(&texts.into_inputs(), &options)).await
}

#[test]
fn test_bedrock_embedding_construction() {
    let client = client(&service());
    assert_eq!(client.model(), TITAN);
    assert_eq!(client.region(), "us-west-2");
}

#[test]
fn test_bedrock_embedding_construction_missing_model_raises() {
    let builder = BedrockEmbeddingClient::builder().environment(Environment::empty());
    let error = builder.region("us-west-2").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

#[tokio::test]
async fn test_bedrock_embedding_get_embeddings() {
    let service = service();
    let client = client(&service);
    let result = embed(&client, vec!["hello", "world"], EmbeddingOptions::new());
    let result = result.await.unwrap();
    assert_eq!(result.len(), 2);
    assert!(result.iter().all(|it| it.dimensions() == Some(3)));
    assert_eq!(result[0].model.as_deref(), Some(TITAN));
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 10);
    assert_eq!(result.usage, Some(usage));

    let calls = service.calls();
    assert_eq!(calls.len(), 2);
    let texts: BTreeSet<_> = calls
        .iter()
        .map(|call| call["inputText"].as_str())
        .collect();
    assert_eq!(texts, BTreeSet::from([Some("hello"), Some("world")]));
    assert!(
        service
            .requests()
            .iter()
            .all(|it| it.path.ends_with("/invoke"))
    );
}

#[tokio::test]
async fn test_bedrock_embedding_get_embeddings_empty_input() {
    let service = service();
    let result = embed(&client(&service), Vec::new(), EmbeddingOptions::new()).await;
    assert!(result.unwrap().is_empty());
    assert!(service.requests().is_empty());
}

#[tokio::test]
async fn test_bedrock_embedding_get_embeddings_with_options() {
    let service = service();
    let options = EmbeddingOptions::new()
        .dimensions(5)
        .with("normalize", true);
    let result = embed(&client(&service), vec!["hello"], options)
        .await
        .unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].dimensions(), Some(5));
    let call = &service.calls()[0];
    assert_eq!(call["dimensions"], 5);
    assert_eq!(call["normalize"], true);
}

/// A client always has a model, so only a request can name none.
#[tokio::test]
async fn test_bedrock_embedding_get_embeddings_no_model_raises() {
    let service = service();
    let options = EmbeddingOptions::new().model("");
    let error = embed(&client(&service), vec!["hello"], options)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("model is required"));
    assert!(service.requests().is_empty());
}

#[test]
fn test_bedrock_embedding_default_region() {
    let client = builder().transport(service()).build().unwrap();
    assert_eq!(client.region(), "us-east-1");
}

#[test]
fn test_bedrock_embedding_resolves_region_with_boto3_session() {
    for (region, variable, session, expected) in [
        ("", None, Some("eu-west-1"), "eu-west-1"),
        (
            "us-west-2",
            Some("ap-south-1"),
            Some("eu-west-1"),
            "us-west-2",
        ),
        ("", Some("ap-south-1"), Some("eu-west-1"), "eu-west-1"),
        ("", Some("ap-south-1"), None, "ap-south-1"),
        ("", None, None, "us-east-1"),
    ] {
        let mut environment = Environment::empty();
        if let Some(variable) = variable {
            environment = environment.with("BEDROCK_REGION", variable);
        }
        let opened = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&opened);
        let session = AwsSession::new().region(session.unwrap_or_default());
        let builder = builder().environment(environment).region(region);
        let builder = builder.session(session).connect_with(move |address| {
            seen.lock().unwrap().push(address.to_owned());
            Ok(service())
        });
        assert_eq!(builder.build().unwrap().region(), expected);
        let url = format!("https://bedrock-runtime.{expected}.amazonaws.com");
        assert_eq!(*opened.lock().unwrap(), [url]);
    }
}

#[test]
fn test_bedrock_embedding_reports_boto3_default_region() {
    let environment = Environment::empty().with("AWS_DEFAULT_REGION", "eu-central-1");
    let client = builder().environment(environment).build().unwrap();
    let url = "https://bedrock-runtime.eu-central-1.amazonaws.com";
    assert_eq!(client.service_url(), url);
    assert_eq!(client.region(), "eu-central-1");
}

#[test]
fn test_bedrock_embedding_ignores_boto3_session_when_runtime_client_supplied() {
    let builder = builder().session(AwsSession::new().region("eu-west-1"));
    let client = builder.transport(service()).build().unwrap();
    assert_eq!(client.region(), "us-east-1");
}

#[test]
fn test_bedrock_embedding_reports_region_of_supplied_runtime_client() {
    let environment = Environment::empty().with("BEDROCK_REGION", "ap-south-1");
    let builder = builder().environment(environment);
    let client = builder.transport(service().at(HOST)).build().unwrap();
    assert_eq!(client.region(), "us-west-2");
    assert_eq!(client.service_url(), format!("https://{HOST}"));
}

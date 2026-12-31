use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_bedrock::{AwsSession, BedrockChatClient, BedrockEmbeddingClient, Credentials};
use agent_framework_core::embedding::{EmbeddingClientExt as _, EmbeddingOptions};
use agent_framework_core::{AgentExt as _, Environment, Secret};
use agent_framework_transport::{Transport, TransportRequest};
use serde_json::json;

use crate::service::{Service, hello, in_time, ok, says_hi, whole};

/// The agent sends its instructions and the message with this client.
#[tokio::test]
async fn test_agent_accepts_bedrock_chat_client() {
    let service = Service::json(says_hi());
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let builder = builder.model("test-model").transport(service.clone());
    let agent = ChatAgent::builder(builder.build().unwrap()).instructions("test agent");
    let agent = agent.build().unwrap();
    let answer = in_time(agent.run("hello").into_future()).await.unwrap();
    assert_ne!(answer.text(), "");
    let calls = service.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["modelId"], "test-model");
    assert_eq!(calls[0]["system"], json!([{"text": "test agent"}]));
}

/// A client closes its own connection when it goes away. A connection of the program stays open.
#[tokio::test]
async fn test_bedrock_client_context_ownership() {
    let service = Arc::new(Service::json(says_hi()));
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let given = builder.model("test-model").transport(Arc::clone(&service));
    let given = given.build().unwrap();
    assert_eq!(Arc::strong_count(&service), 2);
    drop(given);
    assert_eq!(Arc::strong_count(&service), 1);
    let request = TransportRequest::new(http::Method::POST, "model/test-model/converse", "{}");
    assert!(service.send(request).await.is_ok());

    let own = Arc::new(Service::json(says_hi()));
    let weak = Arc::downgrade(&own);
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let client = builder.connect_with(move |_| Ok(own)).build().unwrap();
    assert!(weak.upgrade().is_some());
    drop(client);
    assert!(weak.upgrade().is_none());
}

/// The client opens its connection to the address of the region.
#[test]
fn test_init_uses_boto3_session_when_runtime_client_not_supplied() {
    let opened = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&opened);
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let builder = builder.model("amazon.titan-text").region("us-west-2");
    let builder = builder
        .session(AwsSession::new())
        .connect_with(move |address| {
            seen.lock().unwrap().push(address.to_owned());
            Ok(Service::json(says_hi()))
        });
    builder.build().unwrap();
    let expected = ["https://bedrock-runtime.us-west-2.amazonaws.com"];
    assert_eq!(*opened.lock().unwrap(), expected);
}

#[test]
fn test_init_resolves_region_with_boto3_session() {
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
        let session = AwsSession::new().region(session.unwrap_or_default());
        let builder = BedrockChatClient::builder().environment(environment);
        let builder = builder.model("amazon.titan-text").region(region);
        let client = builder.session(session).build().unwrap();
        assert_eq!(client.region(), expected);
        let url = format!("https://bedrock-runtime.{expected}.amazonaws.com");
        assert_eq!(client.service_url(), url);
    }
}

#[test]
fn test_init_ignores_boto3_session_region_when_runtime_client_supplied() {
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let builder = builder.session(AwsSession::new().region("eu-west-1"));
    let client = builder.transport(Service::json(says_hi())).build().unwrap();
    assert_eq!(client.region(), "us-east-1");
    let url = "https://bedrock-runtime.us-east-1.amazonaws.com";
    assert_eq!(client.service_url(), url);
}

#[test]
fn test_init_reports_region_of_supplied_runtime_client() {
    let environment = Environment::empty().with("BEDROCK_REGION", "ap-south-1");
    let service = Service::json(says_hi()).at("bedrock-runtime.eu-west-1.amazonaws.com");
    let builder = BedrockChatClient::builder().environment(environment);
    let client = builder.transport(service).build().unwrap();
    assert_eq!(client.region(), "eu-west-1");
    let url = "https://bedrock-runtime.eu-west-1.amazonaws.com";
    assert_eq!(client.service_url(), url);
}

/// The keys sign the request: the public part and the token go out, the secret part never does.
fn check_signature(service: &Service) {
    let request = service.requests().remove(0);
    let signature = request.headers["authorization"].to_str().unwrap();
    assert!(signature.contains("Credential=access/"), "{signature}");
    assert!(signature.contains("/eu-west-1/bedrock/aws4_request"));
    assert_eq!(request.headers["x-amz-security-token"], "token");
    let headers = request.headers.values();
    assert!(
        headers
            .filter_map(|it| it.to_str().ok())
            .all(|it| !it.contains("secret"))
    );
}

#[tokio::test]
async fn test_constructor_unwraps_session_credentials() {
    let as_text = ["access", "secret", "token"].map(Secret::from);
    let service = Service::json(says_hi());
    let own = service.clone();
    let [access, secret, token] = as_text.clone();
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let builder = builder.model("test-model").region("eu-west-1");
    let builder = builder.access_key(access).secret_key(secret);
    let client = builder.session_token(token).connect_with(|_| Ok(own));
    let client = client.build().unwrap();
    assert_eq!(client.model(), Some("test-model"));
    whole(&client, hello()).await.unwrap();
    check_signature(&service);

    let service = Service::new(|_| ok(json!({"embedding": [1.0]}).to_string()));
    let own = service.clone();
    let builder = BedrockEmbeddingClient::builder().environment(Environment::empty());
    let builder = builder.model("test-model").region("eu-west-1");
    let builder = builder.access_key("access").secret_key("secret");
    let client = builder.session_token("token").connect_with(|_| Ok(own));
    let client = client.build().unwrap();
    assert_eq!(client.model(), "test-model");
    let options = EmbeddingOptions::new();
    in_time(client.embed_one("hello", &options)).await.unwrap();
    check_signature(&service);
}

#[tokio::test]
async fn test_create_session_uses_secret_values() {
    let secret = Secret::from("secret");
    let keys = Credentials::new("access", secret.clone()).with_session_token("token");
    let session = AwsSession::from(keys).region("eu-west-1");
    assert!(!format!("{session:?}").contains("secret"));
    let service = Service::json(says_hi());
    let own = service.clone();
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let builder = builder.model("test-model").session(session);
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    whole(&client, hello()).await.unwrap();
    check_signature(&service);
    assert_eq!(secret.to_string(), "**********");
}

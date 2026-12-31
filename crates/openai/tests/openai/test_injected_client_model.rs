//! `packages/openai/tests/openai/test_injected_client_model.py`.
//!
//! Python gets a ready client of the OpenAI package. Here the program gives a transport.

use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_openai::client::{ClientBuilder, Environment, Responses};
use agent_framework_openai::completions::Completions;
use agent_framework_openai::embeddings::EmbeddingsApi;

use crate::completions;
use crate::embeddings;
use crate::requests::{self, Service, hello};
use crate::test_openai_chat_client_azure::environment;

/// One of the clients. Each has variables of its own for the model.
trait Client: Default + Sized {
    const OPENAI_VARIABLE: &str;
    const AZURE_MODEL: &str;

    /// Makes the client, sends one request, and gives the model of the client.
    fn use_once(builder: ClientBuilder<Self>) -> Option<String>;
}

impl Client for Responses {
    const OPENAI_VARIABLE: &str = "OPENAI_CHAT_MODEL";
    const AZURE_MODEL: &str = "test_responses_deployment";

    fn use_once(builder: ClientBuilder<Self>) -> Option<String> {
        let client = builder.build().unwrap();
        let _ = requests::send(&client, hello(<_>::default()));
        client.model().map(str::to_owned)
    }
}

impl Client for Completions {
    const OPENAI_VARIABLE: &str = "OPENAI_CHAT_COMPLETION_MODEL";
    const AZURE_MODEL: &str = "test_chat_deployment";

    fn use_once(builder: ClientBuilder<Self>) -> Option<String> {
        let client = builder.build().unwrap();
        let _ = completions::send(&client, hello(<_>::default()));
        client.model().map(str::to_owned)
    }
}

impl Client for EmbeddingsApi {
    const OPENAI_VARIABLE: &str = "OPENAI_EMBEDDING_MODEL";
    const AZURE_MODEL: &str = "test_embedding_deployment";

    fn use_once(builder: ClientBuilder<Self>) -> Option<String> {
        let client = builder.build().unwrap();
        let _ = embeddings::embed(&client, &["Hello"], &EmbeddingOptions::new());
        client.model().map(str::to_owned)
    }
}

fn azure<C: Client>() -> ClientBuilder<C> {
    ClientBuilder::default().environment(environment(&[]))
}

fn openai<C: Client>() -> ClientBuilder<C> {
    let environment = Environment::empty()
        .with("OPENAI_API_KEY", "test-dummy-key")
        .with("OPENAI_MODEL", "test_model")
        .with(C::OPENAI_VARIABLE, "openai-specific")
        .with("AZURE_OPENAI_CHAT_MODEL", "azure-chat")
        .with("AZURE_OPENAI_CHAT_COMPLETION_MODEL", "azure-completion")
        .with("AZURE_OPENAI_EMBEDDING_MODEL", "azure-embedding")
        .with("AZURE_OPENAI_MODEL", "azure-generic");
    ClientBuilder::default().environment(environment)
}

/// Checks the model of the client, also in its request.
fn assert_model<C: Client>(builder: ClientBuilder<C>, service: &Service, model: &str) {
    assert_eq!(C::use_once(builder).as_deref(), Some(model));
    assert_eq!(service.body()["model"], model);
}

fn deployment() -> String {
    "client-deployment".to_owned()
}

fn deployment_wins<C: Client>() {
    let service = Service::new();
    let builder = azure::<C>().azure_transport(service.clone(), Some(deployment()));
    assert_model(builder, &service, "client-deployment");
}

#[test]
fn test_injected_azure_deployment_wins_over_environment() {
    deployment_wins::<Responses>();
    deployment_wins::<Completions>();
    deployment_wins::<EmbeddingsApi>();
}

fn model_wins_over_deployment<C: Client>() {
    let service = Service::new();
    let builder = azure::<C>().azure_transport(service.clone(), Some(deployment()));
    let builder = builder.model("explicit-deployment");
    assert_model(builder, &service, "explicit-deployment");
}

#[test]
fn test_explicit_model_wins_over_injected_deployment_and_environment() {
    model_wins_over_deployment::<Responses>();
    model_wins_over_deployment::<Completions>();
    model_wins_over_deployment::<EmbeddingsApi>();
}

fn environment_counts<C: Client>() {
    let service = Service::new();
    let builder = azure::<C>().azure_transport(service.clone(), None);
    assert_model(builder, &service, C::AZURE_MODEL);
}

#[test]
fn test_injected_azure_client_without_deployment_keeps_environment_fallback() {
    environment_counts::<Responses>();
    environment_counts::<Completions>();
    environment_counts::<EmbeddingsApi>();
}

fn openai_environment_counts<C: Client>() {
    let service = Service::new();
    let builder = openai::<C>().transport(service.clone());
    assert_model(builder, &service, "openai-specific");
}

#[test]
fn test_injected_openai_client_uses_openai_environment() {
    openai_environment_counts::<Responses>();
    openai_environment_counts::<Completions>();
    openai_environment_counts::<EmbeddingsApi>();
}

fn model_wins<C: Client>() {
    let service = Service::new();
    let builder = openai::<C>().transport(service.clone());
    assert_model(builder.model("explicit-model"), &service, "explicit-model");
}

#[test]
fn test_explicit_model_wins_for_injected_openai_client() {
    model_wins::<Responses>();
    model_wins::<Completions>();
    model_wins::<EmbeddingsApi>();
}

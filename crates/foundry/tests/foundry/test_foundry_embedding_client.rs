//! Embeddings with the models of a project and of a Foundry Models endpoint.

use std::time::{Duration, SystemTime};

use agent_framework_core::embedding::{EmbeddingClient as _, EmbeddingOptions};
use agent_framework_core::types::{Content, ErrorKind, UsageDetails};
use agent_framework_core::{Environment, Secret};
use agent_framework_foundry::embeddings::{FoundryEmbeddingSettings, MODELS_SCOPE};
use agent_framework_foundry::project::{AccessToken, CachedCredential, TokenSource};
use agent_framework_foundry::{FoundryEmbeddingClient, FoundryProject};
use agent_framework_openai::client::CredentialError;
use agent_framework_transport::BoxFuture;
use http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::{Value, json};

use crate::embeddings::{MODELS, alone, embed, embed_with, fields, models, numbers, one, vectors};
use crate::foundry::{ENDPOINT, Tokens, own, own_mask};
use crate::requests::{Service, run};

/// The address of the models that belong to [`ENDPOINT`] and to [`MODELS`].
const URL: &str = "https://test.openai.azure.com/openai/v1/";

/// A client with a project that exists already.
fn in_project(service: &Service) -> FoundryEmbeddingClient {
    let builder = FoundryEmbeddingClient::builder().model("text-embedding-3-small");
    builder
        .project(own(service).build().unwrap())
        .build()
        .unwrap()
}

fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
    let pairs = pairs.iter().copied();
    pairs
        .map(|(name, value)| (name.parse().unwrap(), HeaderValue::from_static(value)))
        .collect()
}

/// Options with all fields that Foundry knows.
fn all_options(model: &str, dimensions: usize, more: Value) -> EmbeddingOptions {
    EmbeddingOptions::new()
        .model(model)
        .dimensions(dimensions)
        .with("input_type", "document")
        .with("encoding_format", "float")
        .with("extra_parameters", more)
}

fn image() -> Content {
    Content::data(b"\x89PNG", "image/png")
}

fn refuses_an_image(client: &FoundryEmbeddingClient, service: &Service) {
    let inputs = [Content::text("hello"), image()];
    let error = run(client.embed(&inputs, &EmbeddingOptions::new())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(
        error.message().contains("CohereEmbeddingClient::foundry"),
        "{error}"
    );
    assert!(error.message().contains("index 1"), "{error}");
    assert_eq!(service.requests().len(), 0);
}

mod test_raw_foundry_embedding_client {
    use super::*;

    #[test]
    fn test_text_embeddings() {
        let service = vectors(&[(0, &[0.5]), (1, &[0.25])]);
        embed(&models(&service), &["hello", "world"]).unwrap();
        assert_eq!(service.request().path, "embeddings");
        assert_eq!(service.body()["input"], json!(["hello", "world"]));
        assert_eq!(service.body()["model"], "test-model");
        assert_eq!(
            service.request().headers["authorization"],
            "Bearer test-key"
        );
    }

    #[test]
    fn test_models_endpoint_uses_openai_v1_route() {
        let cognitive = "https://test.cognitiveservices.azure.com";
        let gateway = "https://gateway.azure-api.net/foundry";
        for (endpoint, expected) in [
            (MODELS.to_owned(), URL.to_owned()),
            ("https://test.openai.azure.com/".to_owned(), URL.to_owned()),
            (cognitive.to_owned(), format!("{cognitive}/openai/v1/")),
            (format!("{gateway}/models"), format!("{gateway}/openai/v1/")),
            (
                format!("{gateway}/openai/v1"),
                format!("{gateway}/openai/v1/"),
            ),
        ] {
            let (builder, opened) = alone(&Service::new(), &[]);
            let builder = builder.model("test-model").api_key("test-key");
            let client = builder.endpoint(endpoint).build().unwrap();
            assert_eq!(opened.all(), [expected.as_str()]);
            assert_eq!(client.service_url(), expected);
        }
    }

    #[test]
    fn test_serverless_endpoint_raises() {
        for endpoint in [
            "https://my-endpoint.inference.ai.azure.com",
            "https://cohere-embed.eastus.models.ai.azure.com",
        ] {
            let (builder, opened) = alone(&Service::new(), &[]);
            let builder = builder.model("test-model").api_key("test-key");
            let error = builder.endpoint(endpoint).build().unwrap_err();
            assert!(error.message().contains("Serverless endpoint"), "{error}");
            assert_eq!(opened.all(), [""; 0]);
        }
    }

    /// Gives `first`, then `second`. The first one is good for so many seconds.
    struct Source(u64, std::sync::atomic::AtomicUsize);

    impl TokenSource for Source {
        fn fetch<'a>(
            &'a self,
            scope: &'a str,
        ) -> BoxFuture<'a, Result<AccessToken, CredentialError>> {
            assert_eq!(scope, MODELS_SCOPE);
            let count = self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (token, seconds) = [("first", self.0), ("second", 3600)][count];
            Box::pin(async move {
                Ok(AccessToken {
                    token: token.to_owned(),
                    expires_on: SystemTime::now() + Duration::from_secs(seconds),
                    refresh_on: None,
                })
            })
        }
    }

    #[test]
    fn test_models_endpoint_token_credential_caches_and_refreshes() {
        assert_eq!(MODELS_SCOPE, "https://cognitiveservices.azure.com/.default");
        for (seconds, expected) in [(3600, ["first", "first"]), (1, ["first", "second"])] {
            let service = one();
            let credential = CachedCredential::new(Source(seconds, 0.into()));
            let builder = alone(&service, &[]).0.model("test-model");
            let client = builder.endpoint("https://test.services.ai.azure.com");
            let client = client.credential(credential).build().unwrap();
            for _ in 0..2 {
                embed(&client, &["hello"]).unwrap();
            }
            let requests = service.requests();
            let tokens = requests
                .iter()
                .map(|it| it.headers["authorization"].clone());
            let tokens: Vec<_> = tokens.collect();
            assert_eq!(tokens, expected.map(|token| format!("Bearer {token}")));
        }
    }

    #[test]
    fn test_models_endpoint_user_agent_on_wire() {
        for (switch, is_named) in [("", true), ("true", false)] {
            let service = one();
            let switch = [("AGENT_FRAMEWORK_USER_AGENT_DISABLED", switch)];
            let builder = alone(&service, &switch)
                .0
                .model("test-model")
                .api_key("test-key");
            let builder = builder.headers(headers(&[
                ("x-test", "value"),
                ("user-agent", "custom/1.0"),
            ]));
            let client = builder
                .endpoint("https://test.services.ai.azure.com")
                .build();
            embed(&client.unwrap(), &["hello"]).unwrap();
            let headers = service.request().headers;
            assert_eq!(headers["x-test"], "value");
            let agent = headers["user-agent"].to_str().unwrap();
            assert!(agent.contains("custom/1.0"), "{agent}");
            assert_eq!(
                agent.starts_with("agent-framework-rust/"),
                is_named,
                "{agent}"
            );
        }
    }

    #[test]
    fn test_models_endpoint_requires_credential() {
        let builder = alone(&Service::new(), &[]).0.model("test-model");
        let error = builder.endpoint(MODELS).build().unwrap_err();
        assert!(
            error.message().contains("'api_key' or 'credential'"),
            "{error}"
        );
    }

    #[test]
    fn test_image_content_raises() {
        let service = one();
        refuses_an_image(&models(&service), &service);
    }

    #[test]
    fn test_empty_input() {
        let service = one();
        assert_eq!(embed(&models(&service), &[]).unwrap().len(), 0);
        assert_eq!(service.requests().len(), 0);
    }

    #[test]
    fn test_options_passed_through() {
        let service = one();
        let options = all_options("custom-model", 512, json!({"truncate": "END"}));
        embed_with(&models(&service), &["hello"], &options).unwrap();
        let expected = json!({
            "model": "custom-model",
            "dimensions": 512,
            "encoding_format": "float",
            "truncate": "END",
            "input_type": "document",
        });
        assert_eq!(fields(&service), expected);
    }

    #[test]
    fn test_unsupported_content_type_raises() {
        let inputs = [Content::error("fail")];
        let client = models(&one());
        let error = run(client.embed(&inputs, &EmbeddingOptions::new())).unwrap_err();
        assert!(
            error.message().contains("Unsupported Content type 'error'"),
            "{error}"
        );
    }

    #[test]
    fn test_usage_metadata() {
        let found = embed(&models(&one()), &["hello"]).unwrap();
        assert_eq!(found.usage.unwrap().get(UsageDetails::INPUT), Some(10));
    }

    #[test]
    fn test_project_client_text_embeddings() {
        let service = one();
        let client = in_project(&service);
        let found = embed(&client, &["hello"]).unwrap();
        assert_eq!(service.requests().len(), 1);
        assert_eq!(service.request().path, "embeddings");
        assert_eq!(service.body()["input"], json!(["hello"]));
        assert_eq!(service.body()["model"], "text-embedding-3-small");
        // The login is the one of the project.
        assert_eq!(
            service.request().headers["authorization"],
            "Bearer secret-1"
        );
        assert_eq!(numbers(&found), [[0.5, 0.25, 2.0]]);
        assert_eq!(found[0].dimensions(), Some(3));
        assert_eq!(found[0].model.as_deref(), Some("test-model"));
        let usage = found.usage.unwrap();
        assert_eq!(usage.get(UsageDetails::INPUT), Some(10));
        assert_eq!(usage.get(UsageDetails::TOTAL), Some(10));
        assert_eq!(client.service_url(), URL);
    }

    #[test]
    fn test_project_client_options_and_response_order() {
        let service = vectors(&[(1, &[0.25]), (0, &[0.5])]);
        let options = all_options("text-embedding-3-large", 256, json!({"custom": "value"}));
        let found = embed_with(&in_project(&service), &["first", "second"], &options).unwrap();
        assert_eq!(service.body()["input"], json!(["first", "second"]));
        let expected = json!({
            "model": "text-embedding-3-large",
            "dimensions": 256,
            "encoding_format": "float",
            "custom": "value",
            "input_type": "document",
        });
        assert_eq!(fields(&service), expected);
        assert_eq!(numbers(&found), [[0.5], [0.25]]);
    }

    /// The error for a vector in this text.
    fn unreadable(vector: &str) -> agent_framework_core::types::Error {
        let data = json!([{"index": 0, "embedding": vector}]);
        let answer = json!({"data": data, "model": "test-model"});
        let service = Service::with(StatusCode::OK, &answer);
        let options = EmbeddingOptions::new().with("encoding_format", "base64");
        let error = embed_with(&in_project(&service), &["hello"], &options).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert!(error.message().contains("input index 0"), "{error}");
        error
    }

    #[test]
    fn test_project_client_base64_rejects_length_that_is_not_a_multiple_of_four() {
        // One number and one more byte.
        let error = unreadable("AAAAPwA=");
        assert!(error.message().contains("5 bytes"), "{error}");
    }

    #[test]
    fn test_project_client_base64_rejects_undecodable_payload() {
        let error = unreadable("!!!not-base64!!!");
        assert!(std::error::Error::source(&error).is_some());
    }

    #[test]
    fn test_project_mode_rejects_images_before_sending_text() {
        let service = one();
        refuses_an_image(&in_project(&service), &service);
    }

    const MODEL: (&str, &str) = ("FOUNDRY_EMBEDDING_MODEL", "text-embedding-3-small");
    const PROJECT: (&str, &str) = ("FOUNDRY_PROJECT_ENDPOINT", ENDPOINT);

    #[test]
    fn test_project_endpoint_from_env_ignores_empty_models_endpoint() {
        let service = one();
        let empty = [
            ("FOUNDRY_MODELS_ENDPOINT", ""),
            ("FOUNDRY_MODELS_API_KEY", ""),
        ];
        let (builder, opened) = alone(&service, &[PROJECT, MODEL, empty[0], empty[1]]);
        let builder = builder.credential(Tokens::default());
        let client = builder
            .headers(headers(&[("x-test", "value")]))
            .build()
            .unwrap();
        embed(&client, &["hello"]).unwrap();
        assert_eq!(opened.all().last().unwrap(), URL);
        assert_eq!(
            client.settings().project_endpoint.as_deref(),
            Some(ENDPOINT)
        );
        let sent = service.request().headers;
        assert_eq!(sent["x-test"], "value");
        let agent = sent["user-agent"].to_str().unwrap();
        assert!(agent.starts_with("agent-framework-rust/"), "{agent}");
    }

    #[test]
    fn test_project_endpoint_requires_credential() {
        let builder = || alone(&Service::new(), &[PROJECT, MODEL]).0;
        let error = builder().build().unwrap_err();
        assert!(
            error.message().contains("Azure credential is required"),
            "{error}"
        );
        let error = builder().api_key("test-key").build().unwrap_err();
        assert!(
            error.message().contains("A token credential is required"),
            "{error}"
        );
    }

    #[test]
    fn test_explicit_project_and_models_sources_raise() {
        let project = || own(&Service::new()).build().unwrap();
        for with_client in [true, false] {
            for with_key in [true, false] {
                let builder = alone(&Service::new(), &[])
                    .0
                    .model("text-embedding-3-small");
                let builder = if with_client {
                    builder.project(project())
                } else {
                    builder.project_endpoint(ENDPOINT)
                };
                let builder = if with_key {
                    builder.api_key("test-key")
                } else {
                    builder.endpoint(MODELS)
                };
                let error = builder.build().unwrap_err();
                let text = "cannot be combined with Foundry Models";
                assert!(error.message().contains(text), "{error}");
            }
        }
    }

    #[test]
    fn test_blank_explicit_models_values_do_not_conflict_with_project_client() {
        for blank in ["", "   "] {
            let builder = alone(&Service::new(), &[])
                .0
                .model("text-embedding-3-small");
            let builder = builder.project(own(&Service::new()).build().unwrap());
            let client = builder.endpoint(blank).api_key(blank).build().unwrap();
            assert_eq!(client.service_url(), URL);
            assert_eq!(client.settings().endpoint, None);
        }
    }

    #[test]
    fn test_legacy_models_endpoint_wins_when_both_env_endpoints_are_set() {
        let both = [
            ("FOUNDRY_MODELS_ENDPOINT", MODELS),
            ("FOUNDRY_MODELS_API_KEY", "test-key"),
        ];
        let service = one();
        let (builder, opened) = alone(&service, &[PROJECT, MODEL, both[0], both[1]]);
        let client = builder.build().unwrap();
        assert_eq!(opened.all(), [URL]);
        assert_eq!(client.settings().endpoint.as_deref(), Some(MODELS));
        assert_eq!(client.settings().project_endpoint, None);
    }

    #[test]
    fn test_settings_from_env() {
        let service = one();
        let variables = [
            (
                "FOUNDRY_MODELS_ENDPOINT",
                "https://env.services.ai.azure.com/models",
            ),
            ("FOUNDRY_MODELS_API_KEY", "env-key"),
            ("FOUNDRY_EMBEDDING_MODEL", "env-model"),
        ];
        let (builder, opened) = alone(&service, &variables);
        let client = builder.build().unwrap();
        assert_eq!(client.model(), "env-model");
        assert_eq!(opened.all(), ["https://env.openai.azure.com/openai/v1/"]);
        embed(&client, &["hello"]).unwrap();
        let sent = service.request().headers;
        assert_eq!(sent["authorization"], "Bearer env-key");
        let agent = sent["user-agent"].to_str().unwrap();
        assert!(agent.starts_with("agent-framework-rust/"), "{agent}");
    }
}

#[expect(
    clippy::module_inception,
    reason = "in Python the file and the class have the same name"
)]
mod test_foundry_embedding_client {
    use super::*;

    #[test]
    fn test_text_embeddings() {
        let found = embed(&models(&one()), &["hello"]).unwrap();
        assert_eq!(numbers(&found), [[0.5, 0.25, 2.0]]);
    }

    #[test]
    fn test_accepts_secret_string_or_key_credential() {
        let service = one();
        let builder = alone(&service, &[]).0.model("test-model").endpoint(MODELS);
        let client = builder.api_key(Secret::from("test-key")).build().unwrap();
        embed(&client, &["hello"]).unwrap();
        assert_eq!(
            service.request().headers["authorization"],
            "Bearer test-key"
        );
    }

    fn provider(client: &FoundryEmbeddingClient) -> String {
        client.info().provider.unwrap()
    }

    #[test]
    fn test_otel_provider_name_default() {
        assert_eq!(provider(&models(&Service::new())), "azure.ai.foundry");
    }

    #[test]
    fn test_otel_provider_name_override() {
        let builder = alone(&Service::new(), &[])
            .0
            .model("test-model")
            .endpoint(MODELS);
        let client = builder.api_key("test-key").provider("custom-provider");
        assert_eq!(provider(&client.build().unwrap()), "custom-provider");
    }

    #[test]
    fn test_project_otel_provider_name() {
        assert_eq!(provider(&in_project(&Service::new())), "azure.ai.foundry");
    }

    /// The headers of a client can hold a key, so they are not saved. Python saves them.
    #[test]
    fn test_project_client_serialization_round_trip() {
        let service = one();
        let builder = FoundryEmbeddingClient::builder().model("text-embedding-3-small");
        let builder = builder.project(own(&Service::new()).build().unwrap());
        let client = builder
            .headers(headers(&[("x-test", "value")]))
            .build()
            .unwrap();
        let saved = serde_json::to_value(client.settings()).unwrap();
        let expected = json!({
            "model": "text-embedding-3-small",
            "provider": "azure.ai.foundry",
            "project_endpoint": ENDPOINT,
        });
        assert_eq!(saved, expected);
        let saved: FoundryEmbeddingSettings = serde_json::from_value(saved).unwrap();
        let project: FoundryProject = own(&service).usage(own_mask()).build().unwrap();
        let restored = FoundryEmbeddingClient::builder().environment(Environment::empty());
        let restored = restored.settings(saved).project(project).build().unwrap();
        assert_eq!(restored.settings(), client.settings());
        embed(&restored, &["hello"]).unwrap();
        assert_eq!(service.requests().len(), 1);
    }
}

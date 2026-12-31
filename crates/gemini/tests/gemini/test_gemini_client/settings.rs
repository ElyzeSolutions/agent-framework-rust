use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{ChatClient, ChatOptions, Environment, Secret};
use agent_framework_gemini::embedding::GeminiEmbeddingClient;
use agent_framework_gemini::{GeminiChatClient, GeminiChatClientBuilder};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use serde_json::json;

use crate::service::{Service, answer, ask, builder, client, hello, open, send, whole};

fn environment(variables: &[(&str, &str)]) -> Environment {
    let add = |all: Environment, (name, value): &(&str, &str)| all.with(*name, *value);
    variables.iter().fold(Environment::empty(), add)
}

#[test]
fn test_agent_accepts_gemini_chat_clients() {
    let client: Arc<dyn ChatClient> = Arc::new(client());
    let agent = ChatAgent::builder_with(Arc::clone(&client)).instructions("test agent");
    assert!(Arc::ptr_eq(agent.build().unwrap().client(), &client));
}

/// Where a client connected, and the first request that it sent.
struct Sent {
    client: GeminiChatClient,
    address: String,
    path: String,
    key: Option<String>,
    token: Option<String>,
}

/// Builds a client, and sends one request through a transport in place of the network.
fn sent(builder: GeminiChatClientBuilder) -> Sent {
    let service = Service::whole(answer(json!([{"text": "Hi"}])));
    let address = Arc::new(Mutex::new(String::new()));
    let (seen, transport) = (Arc::clone(&address), service.clone());
    let client = builder.connect_with(move |address| {
        address.clone_into(&mut seen.lock().unwrap());
        Ok(transport)
    });
    let client = client.build().unwrap();
    let options = ChatOptions {
        model: client.model().is_none().then(|| "gemini-2.5-flash".into()),
        ..ChatOptions::default()
    };
    send(&client, whole(options)).unwrap();
    let request = service.request();
    let header = |name| Some(request.headers.get(name)?.to_str().unwrap().to_owned());
    let address = address.lock().unwrap().clone();
    Sent {
        client,
        address,
        key: header("x-goog-api-key"),
        token: header("authorization"),
        path: request.path,
    }
}

fn token() -> Arc<str> {
    "test-token".into()
}

fn error(builder: GeminiChatClientBuilder) -> String {
    let error = builder
        .connect_with(|_| Ok(Service::default()))
        .build()
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    error.message().to_owned()
}

const DEVELOPER: &str = "https://generativelanguage.googleapis.com";
const VERTEX: &str = "https://aiplatform.googleapis.com";

/// The connection ends with the last client. A transport of the program lives on, because the program still has it.
#[test]
fn test_gemini_client_context_ownership() {
    struct Counted(#[expect(dead_code, reason = "only its life counts")] Arc<()>);
    impl Transport for Counted {
        fn send(
            &self,
            _: TransportRequest,
        ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
            unreachable!("nothing is sent")
        }
    }
    let alive = Arc::new(());
    let held = Counted(Arc::clone(&alive));
    let own = builder()
        .enterprise(true)
        .project("test-project")
        .location("us-central1");
    let own = own
        .credentials(token())
        .connect_with(move |_| Ok(held))
        .build()
        .unwrap();
    let second = own.clone();
    drop(own);
    assert_eq!(Arc::strong_count(&alive), 2);
    drop(second);
    assert_eq!(Arc::strong_count(&alive), 1);

    let service = Service::whole(answer(json!([{"text": "Hi"}])));
    drop(
        builder()
            .model("test-model")
            .transport(service.clone())
            .build()
            .unwrap(),
    );
    assert!(ask(&service, ChatOptions::default()).is_ok());
}

#[test]
fn test_model_stored_on_instance() {
    let client = builder()
        .model("gemini-2.5-pro")
        .transport(Service::default())
        .build();
    assert_eq!(client.unwrap().model(), Some("gemini-2.5-pro"));
}

#[test]
fn test_client_created_from_api_key() {
    let environment = environment(&[("GOOGLE_API_KEY", "test-key-123")]);
    let client = builder().environment(environment).model("gemini-2.5-flash");
    assert_eq!(sent(client).client.model(), Some("gemini-2.5-flash"));
}

#[test]
fn test_client_created_from_google_api_key_env() {
    let environment = environment(&[
        ("GOOGLE_API_KEY", "test-key-123"),
        ("GOOGLE_MODEL", "gemini-2.5-flash-lite"),
    ]);
    let from_environment = || builder().environment(environment.clone());
    for (builder, key) in [
        (from_environment(), "test-key-123"),
        (from_environment().api_key("explicit-key"), "explicit-key"),
        (
            from_environment().api_key(Secret::from("explicit-key")),
            "explicit-key",
        ),
    ] {
        let sent = sent(builder);
        assert_eq!(sent.key.as_deref(), Some(key));
        assert_eq!(sent.path, "v1/models/gemini-2.5-flash-lite:generateContent");
        assert_eq!(sent.client.model(), Some("gemini-2.5-flash-lite"));
        assert_eq!(
            (sent.client.service_url(), sent.address.as_str()),
            (DEVELOPER, DEVELOPER)
        );
    }
}

/// The request goes to the project, with a token and without a key.
fn assert_vertex(variables: &[(&str, &str)], project: &str) -> Sent {
    let builder = builder()
        .environment(environment(variables))
        .credentials(token());
    let sent = sent(builder);
    let start = format!("v1beta1/projects/{project}/locations/global/publishers/google/models/");
    assert!(sent.path.starts_with(&start), "{}", sent.path);
    assert_eq!(sent.token.as_deref(), Some("Bearer test-token"));
    assert_eq!(sent.key, None);
    assert_eq!(
        (sent.client.service_url(), sent.address.as_str()),
        (VERTEX, VERTEX)
    );
    // Without credentials the client uses the ones of the machine. It looks for them with the first request.
    let alone = GeminiChatClient::builder().environment(environment(variables));
    assert_eq!(alone.build().unwrap().service_url(), VERTEX);
    sent
}

#[test]
fn test_client_created_from_vertex_ai_env() {
    assert_vertex(
        &[
            ("GOOGLE_GENAI_USE_VERTEXAI", "true"),
            ("GOOGLE_CLOUD_PROJECT", "test-project"),
            ("GOOGLE_CLOUD_LOCATION", "global"),
        ],
        "test-project",
    );
}

#[test]
fn test_chat_clients_created_from_enterprise_env() {
    assert_vertex(
        &[
            ("GOOGLE_GENAI_USE_ENTERPRISE", "true"),
            ("GOOGLE_CLOUD_PROJECT", "project"),
            ("GOOGLE_CLOUD_LOCATION", "global"),
        ],
        "project",
    );
}

#[test]
fn test_chat_rejects_conflicting_enterprise_and_vertex_flags() {
    let environment = environment(&[
        ("GOOGLE_GENAI_USE_ENTERPRISE", "true"),
        ("GOOGLE_GENAI_USE_VERTEXAI", "false"),
        ("GOOGLE_API_KEY", "test-key"),
    ]);
    let builder = builder().environment(environment).model("gemini-2.5-flash");
    assert!(error(builder).contains("cannot disagree"));
}

#[test]
fn test_google_settings_are_used_when_gemini_aliases_are_present() {
    let sent = assert_vertex(
        &[
            ("GEMINI_API_KEY", "gemini-key"),
            ("GEMINI_MODEL", "gemini-model"),
            ("GOOGLE_API_KEY", "google-key"),
            ("GOOGLE_MODEL", "google-model"),
            ("GOOGLE_GENAI_USE_VERTEXAI", "true"),
            ("GOOGLE_CLOUD_PROJECT", "google-project"),
            ("GOOGLE_CLOUD_LOCATION", "global"),
        ],
        "google-project",
    );
    assert_eq!(sent.client.model(), Some("google-model"));
}

#[test]
fn test_gemini_only_environment_is_not_supported() {
    let environment = environment(&[
        ("GEMINI_API_KEY", "legacy-key"),
        ("GEMINI_MODEL", "legacy-model"),
    ]);
    let own = builder().environment(environment.clone());
    assert!(error(own).contains("GOOGLE_API_KEY"));
    let injected = builder()
        .environment(environment)
        .transport(Service::default());
    assert_eq!(injected.build().unwrap().model(), None);
}

#[test]
fn test_blank_google_key_does_not_fall_back_to_gemini_key() {
    for key in ["", " "] {
        let environment = environment(&[("GOOGLE_API_KEY", key), ("GEMINI_API_KEY", "legacy-key")]);
        let builder = builder().environment(environment).model("gemini-2.5-flash");
        assert!(error(builder).contains("GOOGLE_API_KEY"));
    }
}

#[test]
fn test_missing_api_key_raises_when_no_client_injected() {
    let error = error(builder().model("gemini-2.5-flash"));
    assert!(error.contains("requires an API key when Vertex AI is not enabled"));
}

#[test]
fn test_vertex_ai_express_mode_uses_api_key() {
    let environment = environment(&[
        ("GOOGLE_API_KEY", "test-key-123"),
        ("GOOGLE_GENAI_USE_VERTEXAI", "true"),
    ]);
    let from_environment = || {
        let builder = builder().environment(environment.clone());
        builder.model("gemini-2.5-flash-lite")
    };
    for (builder, key) in [
        (from_environment(), "test-key-123"),
        (from_environment().api_key("explicit-key"), "explicit-key"),
        (
            from_environment().api_key(Secret::from("explicit-key")),
            "explicit-key",
        ),
    ] {
        let sent = sent(builder);
        assert_eq!(sent.key.as_deref(), Some(key));
        assert_eq!(sent.token, None);
        let path = "v1beta1/publishers/google/models/gemini-2.5-flash-lite:generateContent";
        assert_eq!(sent.path, path);
        assert_eq!(sent.client.service_url(), VERTEX);
    }
}

#[test]
fn test_vertex_ai_requires_configuration() {
    let environment = environment(&[("GOOGLE_GENAI_USE_VERTEXAI", "true")]);
    let error = error(builder().environment(environment).model("gemini-2.5-flash"));
    assert!(error.contains("requires Vertex AI credentials or configuration"));
}

#[test]
fn test_vertex_ai_requires_project_and_location_together() {
    let environment = environment(&[
        ("GOOGLE_GENAI_USE_VERTEXAI", "true"),
        ("GOOGLE_CLOUD_PROJECT", "test-project"),
    ]);
    let error = error(builder().environment(environment).model("gemini-2.5-flash"));
    assert!(error.contains("requires both GOOGLE_CLOUD_PROJECT and GOOGLE_CLOUD_LOCATION"));
}

#[test]
fn test_missing_model_raises_on_get_response() {
    let service = Service::default();
    let client = builder().transport(service.clone()).build().unwrap();
    let error = send(&client, hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("model"));
    assert_eq!(service.requests().len(), 0);
}

#[test]
fn test_service_url() {
    let client = builder().transport(Service::default()).build().unwrap();
    assert_eq!(client.service_url(), DEVELOPER);
}

#[test]
fn test_service_url_falls_back_when_sdk_base_url_is_unavailable() {
    let gemini = builder().transport(Service::default()).build().unwrap();
    let vertex = builder()
        .vertex_transport(Service::default())
        .build()
        .unwrap();
    assert_eq!(
        (gemini.service_url(), vertex.service_url()),
        (DEVELOPER, VERTEX)
    );
}

/// The transport says that it goes to Vertex AI, and this wins over the mode of the program.
#[test]
fn test_injected_sdk_routing_is_shared_with_embeddings() {
    let url = "https://custom.example.test/";
    let chat = builder()
        .vertex_transport(Service::default())
        .vertexai(false);
    let chat = chat.base_url(url).build().unwrap();
    let embeddings = GeminiEmbeddingClient::builder().vertex_transport(Service::default());
    let embeddings = embeddings.environment(Environment::empty()).vertexai(false);
    let embeddings = embeddings.base_url(url).build().unwrap();
    assert_eq!(chat.service_url(), "https://custom.example.test");
    assert_eq!(embeddings.service_url(), "https://custom.example.test");

    let service = Service::whole(answer(json!([])));
    let chat = builder().vertex_transport(service.clone()).vertexai(false);
    let chat = chat.model("m").build().unwrap();
    send(&chat, whole(ChatOptions::default())).unwrap();
    assert_eq!(
        service.request().path,
        "v1beta1/publishers/google/models/m:generateContent"
    );
}

#[test]
fn test_injected_sdk_client_ignores_invalid_connection_settings() {
    for name in ["GOOGLE_GENAI_USE_ENTERPRISE", "GOOGLE_GENAI_USE_VERTEXAI"] {
        let environment = environment(&[(name, "not-a-bool"), ("GOOGLE_MODEL", "env-model")]);
        let client = builder()
            .environment(environment)
            .transport(Service::default());
        let client = client.build().unwrap();
        assert_eq!(client.service_url(), DEVELOPER);
        assert_eq!(client.model(), Some("env-model"));
    }
}

#[test]
fn test_injected_sdk_client_without_mode_uses_explicit_mode() {
    let environment = environment(&[("GOOGLE_GENAI_USE_VERTEXAI", "not-a-bool")]);
    let injected = || {
        let builder = builder().environment(environment.clone());
        builder.transport(Service::default())
    };
    for builder in [injected().enterprise(true), injected().vertexai(true)] {
        assert_eq!(builder.build().unwrap().service_url(), VERTEX);
    }
}

#[test]
fn test_owned_client_still_validates_connection_settings() {
    let environment = environment(&[("GOOGLE_GENAI_USE_ENTERPRISE", "not-a-bool")]);
    let builder = builder().environment(environment).api_key("test-key");
    assert!(error(builder).contains("GOOGLE_GENAI_USE_ENTERPRISE"));
}

#[test]
fn test_max_tracked_thought_signatures_rejects_non_positive_values() {
    let builder = builder().max_tracked_thought_signatures(0);
    assert!(error(builder).contains("max_tracked_thought_signatures"));
}

#[test]
fn test_get_response_uses_model_from_options() {
    let service = Service::whole(answer(json!([{"text": "Hi"}])));
    let options = ChatOptions {
        model: Some("gemini-2.5-pro".into()),
        ..ChatOptions::default()
    };
    ask(&service, options).unwrap();
    assert_eq!(
        service.request().path,
        "v1/models/gemini-2.5-pro:generateContent"
    );
}

#[test]
fn test_prepare_config_consumed_keys_are_excluded() {
    let options = ChatOptions {
        model: Some("gemini-2.5-pro".into()),
        instructions: Some("Be helpful.".into()),
        ..open(json!({"model": "other", "instructions": "other"}))
    };
    let body = crate::service::body_of(vec![Message::user("Hi")], options);
    let mut names: Vec<_> = body.as_object().unwrap().keys().collect();
    names.sort_unstable();
    assert_eq!(names, ["contents", "systemInstruction"]);
}

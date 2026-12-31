//! Keys and tokens: when the client asks for them, and that nothing shows them.

use std::error::Error as _;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::types::ErrorKind;
use agent_framework_openai::client::{Environment, OpenAiChatClient, token_from};
use http::{HeaderMap, HeaderValue};

use crate::requests::{Service, builder, hello, send};

const ENDPOINT: &str = "https://test.openai.azure.com";

#[test]
fn a_changing_key_is_read_for_each_request() {
    let service = Service::new();
    let seen = service.clone();
    let asked = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&asked);
    let give = move || {
        let number = count.fetch_add(1, Ordering::Relaxed);
        std::future::ready(Ok(format!("key-{number}")))
    };
    let client = builder()
        .model("test-model")
        .api_key_provider(token_from(give))
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    assert_eq!(asked.load(Ordering::Relaxed), 0);
    for _ in 0..3 {
        let _ = send(&client, hello(<_>::default()));
    }
    let sent = seen.requests();
    let keys: Vec<_> = sent.iter().map(|it| &it.headers["authorization"]).collect();
    assert_eq!(keys, ["Bearer key-0", "Bearer key-1", "Bearer key-2"]);
    assert!(keys.iter().all(|key| key.is_sensitive()));
}

#[test]
fn a_request_without_a_token_does_not_leave() {
    let service = Service::new();
    let seen = service.clone();
    let client = builder()
        .model("test-model")
        .azure_endpoint(ENDPOINT)
        .credential(token_from(async || Err("not signed in".into())))
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    let error = send(&client, hello(<_>::default())).unwrap_err();
    assert!(error.kind().is_chat_client());
    assert!(error.source().is_some());
    assert!(seen.requests().is_empty());
}

#[test]
fn a_key_that_cannot_be_a_header_is_not_in_the_error() {
    let client = builder()
        .model("test-model")
        .api_key("secret\nkey")
        .connect_with(|_| Ok(Service::new()))
        .build()
        .unwrap();
    let error = send(&client, hello(<_>::default())).unwrap_err();
    let mut texts = format!("{error} {error:?}");
    let mut cause = error.source();
    while let Some(next) = cause {
        write!(texts, "{next} {next:?}").unwrap();
        cause = next.source();
    }
    assert!(!texts.contains("secret"), "{texts}");
}

#[test]
fn no_text_about_a_client_has_a_secret() {
    let headers = HeaderMap::from_iter([(
        "x-gateway-token".parse().unwrap(),
        HeaderValue::from_static("secret-header"),
    )]);
    let environment = Environment::empty()
        .with("AZURE_OPENAI_API_KEY", "secret-variable")
        .with("AZURE_OPENAI_ENDPOINT", ENDPOINT)
        .with("AZURE_OPENAI_MODEL", "test-model");
    assert!(!format!("{environment:?}").contains("secret"));
    let builder = OpenAiChatClient::builder().environment(environment);
    let client = builder.headers(headers).build().unwrap();
    let service = client.service();
    assert_eq!(service.header_names, ["x-gateway-token"]);
    let text = format!("{client:?} {}", serde_json::to_string(service).unwrap());
    assert!(!text.contains("secret"), "{text}");
}

#[test]
fn a_client_without_any_setting_says_what_is_missing() {
    let error = builder().build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("OpenAI credentials are required"));
    // An empty variable is no key.
    let empty = Environment::empty().with("OPENAI_API_KEY", "");
    let error = OpenAiChatClient::builder().environment(empty).build();
    assert!(
        error
            .unwrap_err()
            .message()
            .contains("credentials are required")
    );
}

#[test]
fn a_client_names_itself_and_the_program() {
    let agent = |disabled: &str, own: Option<&'static str>| {
        let service = Service::new();
        let seen = service.clone();
        let environment =
            Environment::empty().with("AGENT_FRAMEWORK_USER_AGENT_DISABLED", disabled);
        let own = own.map(|own| ("user-agent".parse().unwrap(), HeaderValue::from_static(own)));
        let client = OpenAiChatClient::builder()
            .environment(environment)
            .model("test-model")
            .api_key("test-key")
            .headers(own.into_iter().collect())
            .connect_with(|_| Ok(service))
            .build()
            .unwrap();
        let _ = send(&client, hello(<_>::default()));
        let sent = seen.request();
        let value = sent.headers.get("user-agent");
        value.map(|value| value.to_str().unwrap().to_owned())
    };
    let name = agent("", None).unwrap();
    assert!(name.starts_with("agent-framework-rust/"));
    assert_eq!(
        agent("", Some("my-program/1")),
        Some(format!("{name} my-program/1"))
    );
    assert_eq!(agent("true", None), None);
    assert_eq!(
        agent("true", Some("my-program/1")).as_deref(),
        Some("my-program/1")
    );
}

/// A program writes `Debug` into its log.
#[test]
fn debug_shows_no_credential_of_a_server_or_an_address() {
    let secret = "private-value";
    let address = format!("https://user:{secret}@mcp.example/api?key={secret}");
    let server = agent_framework_openai::request::HostedMcpServer {
        name: "crm".into(),
        url: address.clone(),
        ..Default::default()
    };
    let tool = serde_json::json!({"type": "mcp", "authorization": secret});
    let options = crate::requests::open(serde_json::json!({"tools": [tool]}));
    let client = builder()
        .model("m")
        .api_key("k")
        .base_url(address.as_str())
        .build()
        .unwrap();
    let completions = crate::completions::builder().model("m").api_key(secret);
    let completions = completions.base_url(address.as_str()).build().unwrap();
    let embeddings = crate::embeddings::builder().model("m").api_key(secret);
    let embeddings = embeddings.base_url(address.as_str()).build().unwrap();
    let request = hello(options);
    let body = client.prepare(&request).unwrap();
    let completion = completions.prepare(&request).unwrap();
    assert!(body.to_json().unwrap().to_string().contains(secret));
    for text in [
        format!("{server:?}"),
        format!("{client:?}"),
        format!("{request:?}"),
        format!("{body:?}"),
        format!("{completions:?}"),
        format!("{completion:?}"),
        format!("{embeddings:?}"),
    ] {
        assert!(!text.contains(secret), "{text}");
    }
}

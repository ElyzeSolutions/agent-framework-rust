//! `OpenAIRequestPoliciesTests.cs`

use agent_framework_core::{ChatOptions, ChatRequest};
use agent_framework_openai::client::OpenAiChatClient;
use http::{HeaderMap, HeaderName, HeaderValue};

use crate::requests::{Service, builder, hello, send, whole};

fn client(service: &Service, headers: &[(&'static str, &'static str)]) -> OpenAiChatClient {
    let headers = headers.iter().map(|(name, value)| {
        (
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        )
    });
    let builder = builder().model("test-model").api_key("test-key");
    let builder = builder.headers(headers.collect::<HeaderMap>());
    let service = service.clone();
    builder.connect_with(|_| Ok(service)).build().unwrap()
}

/// The `User-Agent` of a request.
fn agent(own: Option<&'static str>, request: ChatRequest) -> String {
    let service = Service::new();
    let own: Vec<_> = own.into_iter().map(|own| ("user-agent", own)).collect();
    let _ = send(&client(&service, &own), request);
    let value = service.request().headers["user-agent"].clone();
    value.to_str().unwrap().to_owned()
}

#[test]
fn no_policy_registered_meai_user_agent_still_emitted() {
    let agent = agent(None, whole(hello(ChatOptions::default())));
    assert!(agent.starts_with("agent-framework-rust/"));
}

#[test]
fn add_policy_custom_header_add_stacks_with_meai_user_agent() {
    let agent = agent(Some("extra-sdk/9.9"), whole(hello(ChatOptions::default())));
    assert!(agent.starts_with("agent-framework-rust/"));
    assert!(agent.ends_with(" extra-sdk/9.9"));
}

/// In .NET the own text can replace the name. Here it always comes after it.
#[test]
fn add_policy_response_streaming_custom_user_agent_is_applied() {
    let agent = agent(Some("my-sdk/1.0"), hello(ChatOptions::default()));
    assert!(agent.starts_with("agent-framework-rust/"));
    assert!(agent.ends_with(" my-sdk/1.0"));
}

#[test]
fn get_service_per_client_isolation() {
    let shared = Service::new();
    let one = client(&shared, &[("x-one", "1")]);
    let two = client(&shared, &[("x-two", "2")]);
    for client in [&one, &two, &one] {
        let _ = send(client, hello(ChatOptions::default()));
    }
    let requests = shared.requests();
    let has = |name: &str| -> Vec<bool> {
        let headers = requests.iter().map(|request| &request.headers);
        headers.map(|headers| headers.contains_key(name)).collect()
    };
    assert_eq!(has("x-one"), [true, false, true]);
    assert_eq!(has("x-two"), [false, true, false]);
}

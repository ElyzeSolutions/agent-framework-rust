//! How a client begins and ends, and to where it sends.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_core::{ChatOptions, Delivery, Environment, Secret};
use agent_framework_mistral::{MistralChatClient, MistralChatClientBuilder};
use agent_framework_transport::{
    BoxFuture, Login, Transport, TransportError, TransportRequest, TransportResponse, secret_header,
};
use http::HeaderMap;
use http::header::AUTHORIZATION;
use serde_json::json;

use crate::service::{
    Server, ask, builder, event, hello, open, say, send, stream_answer, whole_answer,
};

fn environment(variables: &[(&str, &str)]) -> Environment {
    let add = |all: Environment, (name, value): &(&str, &str)| all.with(*name, *value);
    variables.iter().fold(Environment::empty(), add)
}

/// Builds a client on a server, and notes the address that it connects to.
fn connected(
    builder: MistralChatClientBuilder,
    server: &Server,
) -> (Result<MistralChatClient>, String) {
    let address = Arc::new(Mutex::new(String::new()));
    let (seen, server) = (Arc::clone(&address), server.clone());
    let builder = builder.connect_with(move |address| {
        address.clone_into(&mut seen.lock().unwrap());
        Ok(server)
    });
    let client = builder.build();
    let address = address.lock().unwrap().clone();
    (client, address)
}

#[test]
fn test_mistral_chat_construction_env() {
    let variables = [
        ("MISTRAL_CHAT_MODEL", "mistral-large-latest"),
        ("MISTRAL_API_KEY", "test-key"),
    ];
    let client = MistralChatClient::builder().environment(environment(&variables));
    let client = client.build().unwrap();
    assert_eq!(client.model(), Some("mistral-large-latest"));
}

#[test]
fn test_mistral_chat_construction_with_params() {
    for key in [
        Secret::from("test-key"),
        Secret::from("test-key".to_owned()),
    ] {
        let server = Server::whole(say("ok"));
        let client = builder().model("mistral-large-latest").api_key(key);
        let client = connected(client, &server).0.unwrap();
        assert_eq!(client.model(), Some("mistral-large-latest"));
        send(
            &client,
            hello(ChatOptions::default()).with_delivery(Delivery::Whole),
        )
        .unwrap();
        let request = server.request();
        assert_eq!(request.call.idle_timeout, Some(Duration::from_secs(60)));
        assert_eq!(request.headers[AUTHORIZATION], "Bearer test-key");
    }
}

#[test]
fn test_mistral_chat_construction_with_server_url() {
    let client = builder()
        .api_key("test-key")
        .server_url("https://custom.mistral.ai");
    let (client, address) = connected(client, &Server::default());
    assert_eq!(client.unwrap().service_url(), "https://custom.mistral.ai");
    assert_eq!(address, "https://custom.mistral.ai");
}

#[test]
fn test_mistral_chat_construction_with_client_needs_no_api_key() {
    let server = Server::whole(say("ok"));
    ask(&server, ChatOptions::default()).unwrap();
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn test_mistral_chat_construction_missing_api_key_raises() {
    let error = builder().build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

#[test]
fn test_mistral_chat_service_url_default() {
    let client = builder().api_key("test-key").build().unwrap();
    assert_eq!(client.service_url(), "https://api.mistral.ai");
}

/// A transport of the program with an address, whose life the test sees.
struct Own(
    Server,
    #[expect(dead_code, reason = "only its life counts")] Arc<()>,
);

impl Transport for Own {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, std::result::Result<TransportResponse, TransportError>> {
        self.0.send(request)
    }

    fn server_address(&self) -> Option<&'static str> {
        Some("custom.mistral.ai")
    }
}

#[test]
fn test_mistral_chat_close_only_closes_owned_client() {
    let alive = Arc::new(());
    let own = Own(Server::default(), Arc::clone(&alive));
    let owned = builder().api_key("test-key").connect_with(move |_| Ok(own));
    drop(owned.build().unwrap());
    assert_eq!(Arc::strong_count(&alive), 1);

    let shared = Arc::new(Own(Server::default(), Arc::clone(&alive)));
    let injected = builder().transport(Arc::clone(&shared)).build().unwrap();
    assert_eq!(injected.service_url(), "https://custom.mistral.ai");
    drop(injected);
    assert_eq!(Arc::strong_count(&alive), 2);
}

#[test]
fn test_mistral_chat_context_leaves_injected_sdk_client_open() {
    let server = Server::new([whole_answer(say("one")), whole_answer(say("two"))]);
    let shared = Arc::new(server.clone());
    for text in ["one", "two"] {
        let client = builder().transport(Arc::clone(&shared)).build().unwrap();
        let request = hello(ChatOptions::default()).with_delivery(Delivery::Whole);
        assert_eq!(send(&client, request).unwrap().text(), text);
    }
}

#[test]
fn test_mistral_chat_missing_model_raises_at_request() {
    let builder = MistralChatClient::builder().environment(Environment::empty());
    let client = builder.transport(Server::default()).build().unwrap();
    let error = send(&client, hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("Mistral model is required"));
}

/// A transport of the program keeps its own times. The client sets one only when the program asks for it.
#[test]
fn test_get_response_preserves_injected_http_client_timeout() {
    let server = Server::whole(say("hello"));
    ask(&server, ChatOptions::default()).unwrap();
    assert_eq!(server.request().call.idle_timeout, None);
}

#[test]
fn test_injected_sdk_client_endpoint_wins_over_configured_server_url() {
    let variables = environment(&[("MISTRAL_SERVER_URL", "https://env.example")]);
    let own = || Own(Server::default(), Arc::default());
    let from_environment = builder().environment(variables).transport(own());
    let explicit = builder()
        .server_url("https://explicit.example")
        .transport(own());
    for client in [from_environment, explicit] {
        let client = client.build().unwrap();
        assert_eq!(client.service_url(), "https://custom.mistral.ai");
    }
}

#[test]
fn test_get_response_preserves_configured_transport_and_generation_options() {
    let answers = || {
        let event = event(json!({"content": "ok"}), Some("stop"));
        [
            (Delivery::Whole, whole_answer(say("ok"))),
            (Delivery::Streamed, stream_answer([event])),
        ]
    };
    for is_own in [false, true] {
        for (delivery, answer) in answers() {
            let server = Server::new([answer]);
            let client = if is_own {
                // The program signs in itself.
                let key = secret_header("Bearer test-key").unwrap();
                let headers = HeaderMap::from_iter([(AUTHORIZATION, key)]);
                let transport = Login::new(Arc::new(server.clone()), headers);
                builder().transport(transport).build()
            } else {
                let url = "https://configured.example";
                let client = builder().api_key("test-key").server_url(url);
                let (client, address) = connected(client, &server);
                assert_eq!(address, url);
                client
            };
            let options = ChatOptions {
                temperature: Some(0.5),
                max_tokens: Some(32),
                seed: Some(42),
                allow_multiple_tool_calls: Some(false),
                ..open(json!({"safe_prompt": true, "n": 1}))
            };
            let answer = send(&client.unwrap(), hello(options).with_delivery(delivery)).unwrap();
            assert_eq!(answer.text(), "ok");
            let request = server.request();
            assert_eq!(request.path, "v1/chat/completions");
            assert_eq!(request.headers[AUTHORIZATION], "Bearer test-key");
            let expected = json!({
                "model": "mistral-small-latest",
                "stream": delivery == Delivery::Streamed,
                "messages": [{"role": "user", "content": "hi"}],
                "temperature": 0.5,
                "max_tokens": 32,
                "random_seed": 42,
                "parallel_tool_calls": false,
                "safe_prompt": true,
                "n": 1,
            });
            assert_eq!(server.bodies(), [expected]);
        }
    }
}

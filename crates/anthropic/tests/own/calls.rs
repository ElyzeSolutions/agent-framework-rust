//! One call to the service: where it goes, what the transport learns about it, and what an error says.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_framework_anthropic::client::{
    AnthropicClient, Environment, ExtraHeaders, TokenCredential, token_from,
};
use agent_framework_anthropic::response::ServiceError;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatOptions, Values};
use agent_framework_transport::BoxFuture;
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use serde_json::{Value, json};

use crate::requests::{Service, client_of, hello, open, send, streamed, whole};

#[test]
fn a_request_says_how_the_answer_comes() {
    for (is_streamed, accept) in [(true, "text/event-stream"), (false, "application/json")] {
        let service = Service::new();
        let request = hello(ChatOptions::default());
        let request = if is_streamed {
            streamed(request)
        } else {
            whole(request)
        };
        let _ = send(&client_of(&service), request);
        let sent = service.request();
        assert_eq!(sent.method, Method::POST);
        assert_eq!(sent.path, "v1/messages?beta=true");
        assert_eq!(sent.headers["accept"], accept);
        assert_eq!(sent.headers["content-type"], "application/json");
        assert_eq!(sent.headers["anthropic-beta"], "mcp-client-2025-04-04");
        assert_eq!(service.bodies()[0].get("stream").is_some(), is_streamed);
        assert_eq!(sent.call.streamed, is_streamed);
    }
}

#[test]
fn the_transport_learns_about_the_run() {
    #[derive(Clone, PartialEq, Debug)]
    struct Tenant(u8);

    let service = Service::new();
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut request = whole(hello(open(json!({"timeout": 2.5}))));
    request.call.run_id = "run_1".into();
    request.call.index = 3;
    request.call.deadline = Some(deadline);
    request.call.values = Values::new().with(Tenant(7));
    send(&client_of(&service), request).unwrap();
    let call = service.request().call;
    assert_eq!(call.run_id.as_deref(), Some("run_1"));
    assert_eq!(call.call_index, Some(3));
    assert_eq!(call.deadline, Some(deadline));
    assert_eq!(call.idle_timeout, Some(Duration::from_millis(2500)));
    assert_eq!(call.context.get::<Tenant>(), Some(&Tenant(7)));
}

#[test]
fn one_call_can_have_its_own_headers_parameters_and_fields() {
    let service = Service::new();
    let mut request = whole(hello(open(json!({
        "extra_headers": {"x-one": "1", "x-two": "2"},
        "extra_query": {"b": "x y&z", "a": 1, "none": null},
        "extra_body": {"max_tokens": 7, "new_field": true, "stream": true},
    }))));
    let own = HeaderMap::from_iter([("x-two".parse().unwrap(), HeaderValue::from_static("own"))]);
    request.call.values = Values::new().with(ExtraHeaders(own));
    send(&client_of(&service), request).unwrap();
    let sent = service.request();
    assert_eq!(sent.path, "v1/messages?beta=true&a=1&b=x%20y%26z");
    assert_eq!(sent.headers["x-one"], "1");
    assert_eq!(sent.headers["x-two"], "own");
    let body = &service.bodies()[0];
    assert_eq!(
        (&body["max_tokens"], &body["new_field"]),
        (&json!(7), &json!(true))
    );
    assert_eq!(body.get("stream"), None);
}

#[test]
fn a_wrong_setting_of_one_call_does_not_leave() {
    for extra in [
        json!({"timeout": -1}),
        json!({"timeout": "1"}),
        json!({"extra_query": [1]}),
        json!({"extra_query": {"a": [1]}}),
        json!({"extra_headers": {"a b": "1"}}),
        json!({"extra_headers": {"a": "1\n2"}}),
        json!({"additional_beta_flags": ["a\nb"]}),
    ] {
        let service = Service::new();
        let error = send(&client_of(&service), hello(open(extra.clone()))).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest, "{extra}");
        assert_eq!(service.requests().len(), 0);
    }
}

/// Writes down for what the client wants a token.
struct Scopes(Arc<Mutex<Vec<String>>>);

impl TokenCredential for Scopes {
    fn token<'a>(
        &'a self,
        scope: &'a str,
    ) -> BoxFuture<'a, Result<String, agent_framework_anthropic::client::CredentialError>> {
        self.0.lock().unwrap().push(scope.to_owned());
        Box::pin(async { Ok("token".to_owned()) })
    }
}

#[test]
fn foundry_and_vertex_take_a_token() {
    let scopes = Arc::new(Mutex::new(Vec::new()));
    let service = Service::new();
    let builder = AnthropicClient::foundry().environment(Environment::empty());
    let builder = builder.resource("my-resource").model("m");
    let own = service.clone();
    let foundry = builder
        .credential(Scopes(Arc::clone(&scopes)))
        .connect_with(|address| {
            assert_eq!(
                address,
                "https://my-resource.services.ai.azure.com/anthropic/"
            );
            Ok(own)
        });
    let builder = AnthropicClient::vertex().environment(Environment::empty());
    let builder = builder.region("eu").project_id("p").model("../m");
    let own = service.clone();
    let vertex = builder
        .credential(Scopes(Arc::clone(&scopes)))
        .connect_with(|address| {
            assert_eq!(address, "https://aiplatform.eu.rep.googleapis.com/v1/");
            Ok(own)
        });
    let _ = send(&foundry.build().unwrap(), whole(hello(<_>::default())));
    let _ = send(&vertex.build().unwrap(), streamed(hello(<_>::default())));
    let expected = [
        "https://ai.azure.com/.default",
        "https://www.googleapis.com/auth/cloud-platform",
    ];
    assert_eq!(*scopes.lock().unwrap(), expected);
    let requests = service.requests();
    for request in &requests {
        assert_eq!(request.headers["authorization"], "Bearer token");
        assert!(request.headers["authorization"].is_sensitive());
    }
    let path = "projects/p/locations/eu/publishers/anthropic/models/..%2Fm:streamRawPredict";
    assert_eq!(requests[1].path, path);
    let body = &service.bodies()[1];
    assert_eq!((body.get("model"), &body["stream"]), (None, &json!(true)));
    assert!(body["anthropic_version"].is_string());
}

#[test]
fn without_a_token_no_request_leaves() {
    let service = Service::new();
    let own = service.clone();
    let builder = AnthropicClient::builder().environment(Environment::empty());
    let builder = builder
        .model("m")
        .credential(token_from(async || Err("not signed in".into())));
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    let error = send(&client, hello(<_>::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidAuth);
    assert_eq!(service.requests().len(), 0);
}

fn refused(status: u16, body: &str) -> agent_framework_core::types::Error {
    let status = StatusCode::from_u16(status).unwrap();
    let service = Service::texts([(status, body.to_owned())]);
    send(&client_of(&service), hello(<_>::default())).unwrap_err()
}

#[test]
fn the_status_decides_the_kind_of_an_error() {
    for (status, kind) in [
        (400, ErrorKind::ChatClientInvalidRequest),
        (401, ErrorKind::ChatClientInvalidAuth),
        (403, ErrorKind::ChatClientInvalidAuth),
        (429, ErrorKind::ChatClientInvalidRequest),
        (500, ErrorKind::ChatClient),
        (529, ErrorKind::ChatClient),
    ] {
        let body = json!({
            "type": "error", "request_id": "req_1",
            "error": {"type": "some_error", "message": "No."},
        });
        let error = refused(status, &body.to_string());
        assert_eq!(error.kind(), kind, "{status}");
        let cause = error.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(cause.status.unwrap().as_u16(), status);
        assert_eq!(cause.code.as_deref(), Some("some_error"));
        assert_eq!(cause.request_id(), Some("req_1"));
    }
}

/// A gateway sends other forms, or a page.
#[test]
fn an_error_of_any_form_can_be_read() {
    for (body, message) in [
        (json!({"message": "Amazon"}).to_string(), "Amazon"),
        (
            json!([{"error": {"status": "X", "message": "Google"}}]).to_string(),
            "Google",
        ),
        ("<html>gateway</html>".to_owned(), "gateway"),
        (Value::Null.to_string(), "HTTP 502"),
        (String::new(), "HTTP 502"),
    ] {
        let error = refused(502, &body).to_string();
        assert!(error.contains(message), "{error}");
    }
    assert!(refused(502, &"x".repeat(100_000)).to_string().len() < 1_000);
}

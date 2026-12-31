//! One call to the service: where it goes, and what the transport learns about it.

use std::time::{Duration, Instant};

use agent_framework_core::types::{ContinuationToken, ErrorKind, Message};
use agent_framework_core::{ChatClient as _, ChatOptions, ChatRequest, Values};
use agent_framework_openai::client::ExtraHeaders;
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use serde_json::{Value, json};

use crate::requests::{
    Service, body_of, builder, client, client_of, hello, map, open, run, send, whole,
};

const ENDPOINT: &str = "https://test.openai.azure.com";

/// Options that ask for an answer that the service still works on.
fn continuing(id: &Value) -> ChatOptions {
    ChatOptions {
        continuation_token: Some(ContinuationToken(map(json!({"response_id": id})))),
        ..ChatOptions::default()
    }
}

#[test]
fn a_request_says_how_the_answer_comes() {
    for (streamed, accept) in [(true, "text/event-stream"), (false, "application/json")] {
        let service = Service::new();
        let request = hello(ChatOptions::default());
        let request = if streamed { request } else { whole(request) };
        let _ = send(&client_of(&service), request);
        assert_eq!(service.body()["stream"], streamed);
        let sent = service.request();
        assert_eq!(sent.method, Method::POST);
        assert_eq!(sent.path, "responses");
        assert_eq!(sent.headers["accept"], accept);
        assert_eq!(sent.headers["content-type"], "application/json");
        assert_eq!(sent.call.streamed, streamed);
        assert_eq!(sent.call.model.as_deref(), Some("test-model"));
    }
}

#[test]
fn the_transport_learns_about_the_run() {
    #[derive(Clone, PartialEq, Debug)]
    struct Tenant(u8);

    let service = Service::new();
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut request = hello(open(json!({"timeout": 2.5})));
    request.call.run_id = "run_1".into();
    request.call.index = 3;
    request.call.deadline = Some(deadline);
    request.call.values = Values::new().with(Tenant(7));
    let _ = send(&client_of(&service), request);
    let call = service.request().call;
    assert_eq!(call.run_id.as_deref(), Some("run_1"));
    assert_eq!(call.call_index, Some(3));
    assert_eq!(call.deadline, Some(deadline));
    assert_eq!(call.idle_timeout, Some(Duration::from_millis(2500)));
    assert_eq!(call.context.get(), Some(&Tenant(7)));
}

/// The values of a call can hold a secret. No text about the request shows them.
#[test]
fn headers_of_one_call_win_over_the_client() {
    let service = Service::new();
    let seen = service.clone();
    let of_client = HeaderMap::from_iter([
        ("x-a".parse().unwrap(), HeaderValue::from_static("client")),
        ("x-b".parse().unwrap(), HeaderValue::from_static("client")),
    ]);
    let client = builder()
        .model("test-model")
        .api_key("test-key")
        .headers(of_client)
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    let mut request = hello(open(
        json!({"extra_headers": {"X-A": "option", "X-C": "option"}}),
    ));
    let own = HeaderMap::from_iter([("x-c".parse().unwrap(), HeaderValue::from_static("call"))]);
    request.call.values = Values::new().with(ExtraHeaders(own));
    let _ = send(&client, request);
    let sent = seen.request();
    assert_eq!(sent.headers["x-a"], "option");
    assert_eq!(sent.headers["x-b"], "client");
    assert_eq!(sent.headers["x-c"], "call");
    assert!(seen.body().get("extra_headers").is_none());
}

#[test]
fn a_header_that_cannot_be_sent_is_an_error() {
    for headers in [
        json!({"a b": "x"}),
        json!({"x-a": "line\nbreak"}),
        json!({"x-a": 1}),
    ] {
        let service = Service::new();
        let request = hello(open(json!({"extra_headers": headers})));
        let error = send(&client_of(&service), request).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        assert!(service.requests().is_empty());
    }
}

#[test]
fn a_token_asks_for_the_same_answer_again() {
    let service = Service::new();
    let _ = send(&client_of(&service), hello(continuing(&json!("resp_1"))));
    let _ = send(
        &client_of(&service),
        whole(hello(continuing(&json!("resp/1?a=b")))),
    );
    let sent = service.requests();
    assert!(
        sent.iter()
            .all(|it| it.method == Method::GET && it.body.is_empty())
    );
    assert_eq!(sent[0].path, "responses/resp_1?stream=true");
    assert_eq!(sent[1].path, "responses/resp%2F1%3Fa%3Db");
}

#[test]
fn a_token_at_azure_keeps_the_version() {
    let service = Service::new();
    let seen = service.clone();
    let client = builder()
        .model("test-model")
        .api_key("test-key")
        .azure_endpoint(ENDPOINT)
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    let _ = send(&client, hello(continuing(&json!("resp_1"))));
    assert_eq!(
        seen.request().path,
        "responses/resp_1?stream=true&api-version=preview"
    );
}

/// An id of only dots would be the path of something else.
#[test]
fn a_token_without_an_id_is_an_error() {
    for id in [Value::Null, json!(""), json!(5), json!("."), json!("..")] {
        let service = Service::new();
        let error = send(&client_of(&service), hello(continuing(&id))).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        assert!(error.message().contains("response_id"));
        assert!(service.requests().is_empty());
    }
}

#[test]
fn a_stream_that_nobody_reads_sends_nothing() {
    let service = Service::new();
    drop(client_of(&service).respond(hello(ChatOptions::default())));
    assert!(service.requests().is_empty());
}

#[test]
fn a_stopped_run_sends_nothing() {
    let service = Service::new();
    let request = hello(ChatOptions::default());
    request.call.stop.stop("closed");
    let error = send(&client_of(&service), request).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(service.requests().is_empty());
}

/// The first mistake decides, so a program always sees the same error.
#[test]
fn checks_come_in_a_fixed_order() {
    let mut options = open(json!({"response_format": "wrong"}));
    options.temperature = Some(9.0);
    let error = |messages: &[Message], options: &ChatOptions| {
        let request = ChatRequest::new(messages.to_vec(), options.clone());
        client().prepare(&request).unwrap_err().message().to_owned()
    };
    let messages = [Message::user("hi")];
    assert!(error(&[], &options).contains("temperature"));
    options.temperature = None;
    assert!(error(&[], &options).contains("Messages are required"));
    assert!(error(&messages, &options).contains("response_format"));
}

#[test]
fn a_request_without_a_model_is_an_error() {
    let service = Service::new();
    let client = builder().transport(service.clone()).build().unwrap();
    let error = send(&client, hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("model"));
    assert!(service.requests().is_empty());
}

/// The endpoint already has the path, and the client adds it again.
#[test]
fn a_doubled_path_at_azure_gets_a_hint() {
    let service = Service::with(
        StatusCode::NOT_FOUND,
        &json!({"error": {"message": "gone"}}),
    );
    let client = builder()
        .model("test-model")
        .api_key("test-key")
        .azure_endpoint(format!("{ENDPOINT}/openai/v1/"))
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    let error = send(&client, hello(ChatOptions::default())).unwrap_err();
    assert!(error.message().contains("without '/openai/v1'"), "{error}");
}

#[test]
fn many_calls_can_use_one_client() {
    let service = Service::new();
    let client = client_of(&service);
    run(async {
        let calls = (0..20).map(|_| client.respond(hello(ChatOptions::default())).finish());
        futures_util::future::join_all(calls).await
    });
    assert_eq!(service.requests().len(), 20);
}

/// As in Python: a field of `extra_body` takes the place of the one that the client wrote.
#[test]
fn an_extra_body_wins_over_the_fields_of_the_client() {
    let tool = json!({"type": "web_search"});
    let item = json!({"type": "message", "role": "user", "content": "own"});
    let extra = json!({"input": [item], "tools": [tool], "model": "other", "more": {"a": null}});
    let mut options = open(json!({"extra_body": extra, "tools": [{"type": "computer"}]}));
    options.temperature = Some(0.5);
    let sent = body_of(options);
    assert_eq!(sent["input"], json!([item]));
    assert_eq!(sent["tools"], json!([tool]));
    assert_eq!(sent["model"], "other");
    assert_eq!(sent["more"], json!({"a": null}));
    assert_eq!(sent["temperature"], 0.5);
    let text = body_of(open(json!({"extra_body": {"input": "own"}})));
    assert_eq!(
        text["input"],
        json!([{"type": "message", "role": "user", "content": "own"}])
    );
}

/// The client reads the answer in the form that the caller wants. Another value here would break it.
#[test]
fn an_extra_body_does_not_choose_the_form_of_the_answer() {
    let service = Service::new();
    let options = open(json!({"extra_body": {"stream": true}}));
    let _ = send(&client_of(&service), whole(hello(options)));
    assert_eq!(service.body()["stream"], false);
    for wrong in [json!("a"), json!({"input": 1}), json!({"tools": "a"})] {
        let request = hello(open(json!({"extra_body": wrong})));
        let error = client().prepare(&request).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    }
}

/// These are no fields of the body: the service refuses a field that it does not know.
#[test]
fn an_extra_query_goes_into_the_address() {
    let service = Service::new();
    let query = json!({"b": "x y&z", "a": 1, "c": true, "d": null});
    let options = open(json!({"extra_query": query}));
    let _ = send(&client_of(&service), hello(options));
    assert_eq!(service.request().path, "responses?a=1&b=x%20y%26z&c=true");
    assert!(service.body().get("extra_query").is_none());
    for wrong in [json!("a=1"), json!({"a": {"b": 1}})] {
        let request = hello(open(json!({"extra_query": wrong})));
        let error = send(&client_of(&service), request).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    }
    assert_eq!(service.requests().len(), 1);
}

#[test]
fn a_version_of_one_call_wins_at_azure() {
    let service = Service::new();
    let seen = service.clone();
    let client = builder()
        .model("test-model")
        .api_key("test-key")
        .azure_endpoint(ENDPOINT)
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    let options = open(json!({"extra_query": {"api-version": "2025-04-01-preview"}}));
    let _ = send(&client, hello(options));
    let path = seen.request().path;
    assert_eq!(path, "responses?api-version=2025-04-01-preview");
}

/// .NET keeps the number of the last event in its token, so a broken stream goes on after it.
#[test]
fn a_token_with_a_position_goes_on_after_it() {
    let token = |number: Value| {
        let mut options = continuing(&json!("resp_1"));
        let token = options.continuation_token.as_mut().unwrap();
        token.0.insert("sequence_number".into(), number);
        hello(options)
    };
    let service = Service::new();
    let _ = send(&client_of(&service), token(json!(0)));
    let _ = send(&client_of(&service), token(Value::Null));
    // Only a stream has a position.
    let _ = send(&client_of(&service), whole(token(json!(7))));
    let paths: Vec<_> = service.requests().into_iter().map(|it| it.path).collect();
    assert_eq!(
        paths,
        [
            "responses/resp_1?stream=true&starting_after=0",
            "responses/resp_1?stream=true",
            "responses/resp_1",
        ]
    );
    for wrong in [json!(-1), json!("7"), json!(1.5)] {
        let error = send(&client_of(&service), token(wrong)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    }
}

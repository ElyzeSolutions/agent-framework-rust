//! What the client sends, and to which address.

use std::time::{Duration, Instant};

use agent_framework_core::types::{Content, ErrorKind, Message, Role};
use agent_framework_core::{ChatOptions, ChatRequest, Environment, ResponseFormat};
use agent_framework_ollama::OllamaChatClientBuilder;
use http::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use serde_json::{Value, json};

use crate::logs::logs_of;
use crate::service::{
    Answer, Server, assistant, body, builder, client_of, hello, messages, open, send, test_answer,
};

/// The cases of the Ollama package for Python.
#[test]
fn a_host_can_have_many_forms() {
    for (host, address) in [
        ("", "http://127.0.0.1:11434"),
        ("1.2.3.4", "http://1.2.3.4:11434"),
        (":56789", "http://127.0.0.1:56789"),
        ("1.2.3.4:56789", "http://1.2.3.4:56789"),
        ("http://1.2.3.4", "http://1.2.3.4:80"),
        ("https://1.2.3.4", "https://1.2.3.4:443"),
        ("https://1.2.3.4:56789", "https://1.2.3.4:56789"),
        ("example.com/", "http://example.com:11434"),
        ("example.com/path", "http://example.com:11434/path"),
        (
            "HTTPS://Example.com:56789/path/",
            "https://example.com:56789/path",
        ),
        (
            "[0001:002:003:0004::1]",
            "http://[0001:002:003:0004::1]:11434",
        ),
        (
            "[0001:002:003:0004::1]:56789/path",
            "http://[0001:002:003:0004::1]:56789/path",
        ),
        (
            "https://[0001:002:003:0004::1]",
            "https://[0001:002:003:0004::1]:443",
        ),
    ] {
        let environment = Environment::empty().with("OLLAMA_HOST", host);
        let client = builder().environment(environment).model("m");
        let client = client.connect_with(move |found| {
            assert_eq!(found, address);
            Ok(Server::default())
        });
        assert_eq!(client.build().unwrap().service_url(), address);
    }
    for host in [
        "ftp://example.com",
        "example.com:port",
        "example.com:99999",
        "a:secret@b",
    ] {
        let error = builder().host(host).build().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(!error.message().contains("secret"));
    }
}

/// The value of the header with the login.
fn login(builder: OllamaChatClientBuilder) -> Option<HeaderValue> {
    let server = Server::whole(test_answer());
    let transport = server.clone();
    let client = builder
        .connect_with(move |_| Ok(transport))
        .build()
        .unwrap();
    let request =
        hello(ChatOptions::default()).with_delivery(agent_framework_core::Delivery::Whole);
    send(&client, request).unwrap();
    server.request().headers.get(AUTHORIZATION).cloned()
}

#[test]
fn a_key_is_a_header_and_never_a_text_for_people() {
    let environment = crate::service::environment().with("OLLAMA_API_KEY", "se-cret");
    let from_environment = || builder().environment(environment.clone());
    assert_eq!(login(builder()), None);
    let key = login(from_environment()).unwrap();
    assert_eq!(key, "Bearer se-cret");
    assert!(key.is_sensitive());
    assert_eq!(
        login(from_environment().api_key("other")).unwrap(),
        "Bearer other"
    );
    let own = HeaderMap::from_iter([(AUTHORIZATION, HeaderValue::from_static("Basic x"))]);
    assert_eq!(login(from_environment().headers(own)).unwrap(), "Basic x");

    let ((), logs) = logs_of(|| {
        let server = Server::new([Answer::Body(http::StatusCode::UNAUTHORIZED, "no".into())]);
        let client = from_environment()
            .connect_with(move |_| Ok(server))
            .build()
            .unwrap();
        let error = send(&client, hello(ChatOptions::default())).unwrap_err();
        assert!(!format!("{client:?} {error:?} {error}").contains("se-cret"));
    });
    assert!(!logs.concat().contains("se-cret"));
}

#[test]
fn options_go_to_the_place_where_ollama_reads_them() {
    let options = ChatOptions {
        model: Some("other".into()),
        temperature: Some(0.5),
        max_tokens: Some(100),
        response_format: Some(ResponseFormat::JsonObject),
        ..open(json!({
            "top_k": 40, "think": true, "keep_alive": "10m", "num_ctx": null,
            "options": {"mirostat": 1},
        }))
    };
    let expected = json!({
        "model": "other",
        "stream": true,
        "messages": [{"role": "user", "content": "hello world"}],
        "format": "json",
        "think": true,
        "keep_alive": "10m",
        "options": {"temperature": 0.5, "num_predict": 100, "top_k": 40, "mirostat": 1},
    });
    assert_eq!(body(options).unwrap(), expected);
}

#[test]
fn an_option_that_would_do_nothing_is_refused() {
    let user = ChatOptions {
        user: Some("u".into()),
        ..ChatOptions::default()
    };
    for (name, options) in [("user", user), ("num_ctxx", open(json!({"num_ctxx": 1})))] {
        let error = body(options).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        assert!(error.message().contains(name));
    }
}

/// Other providers put a schema into an envelope. Ollama wants the schema alone.
#[test]
fn a_schema_leaves_its_envelope() {
    let schema = json!({"type": "object"});
    let format = |format: Value| {
        let Value::Object(map) = format else {
            panic!("a map");
        };
        let options = ChatOptions {
            response_format: Some(ResponseFormat::Other(map)),
            ..ChatOptions::default()
        };
        body(options).unwrap()["format"].clone()
    };
    let section = json!({"name": "x", "schema": schema});
    assert_eq!(
        format(json!({"type": "json_schema", "json_schema": section})),
        schema
    );
    assert_eq!(
        format(json!({"type": "json_schema", "schema": schema})),
        schema
    );
    assert_eq!(format(json!({"type": "json_object"})), "json");
    assert_eq!(format(json!({"type": "text"})), Value::Null);
}

#[test]
fn a_conversation_keeps_its_thoughts_calls_and_results() {
    let mut call = Content::function_call("c1", "add", r#"{"a": 1}"#);
    call.as_function_call_mut().unwrap().informational_only = false;
    let options = ChatOptions {
        instructions: Some("Be brief.".into()),
        ..ChatOptions::default()
    };
    let parts = vec![Content::text("3"), Content::data(b"image", "image/png")];
    let request = vec![
        Message::new(Role::from("developer"), vec![Content::text("Add.")]),
        assistant(vec![
            Content::reasoning("Hm, "),
            Content::reasoning("so."),
            Content::text("OK"),
            call,
        ]),
        Message::tool(vec![Content::function_result("c1", parts)]),
    ];
    let body = crate::service::prepare(request, options).unwrap();
    let expected = json!([
        {"role": "system", "content": "Be brief."},
        {"role": "system", "content": "Add."},
        {
            "role": "assistant", "content": "OK", "thinking": "Hm, so.",
            "tool_calls": [{"function": {"name": "add", "arguments": {"a": 1}}}],
        },
        {"role": "tool", "content": "3", "tool_name": "add"},
    ]);
    assert_eq!(body["messages"], expected);
}

#[test]
fn a_file_that_ollama_does_not_get_is_in_the_log() {
    let address = Content::uri("https://example.com/a.png?sig=1", Some("image/png")).unwrap();
    let message = Message::new(Role::USER, vec![Content::text("Look"), address]);
    let (sent, logs) = logs_of(|| messages(vec![message]));
    assert_eq!(sent, [json!({"role": "user", "content": "Look"})]);
    assert!(logs.concat().contains("WARN") && !logs.concat().contains("sig="));
}

#[test]
fn a_very_long_conversation_takes_linear_time() {
    let start = Instant::now();
    let mut all = Vec::new();
    for turn in 0..10_000 {
        let id = format!("call-{turn}");
        all.push(Message::user("Go on"));
        all.push(assistant(vec![Content::function_call(&id, "f", "{}")]));
        all.push(Message::tool(vec![Content::function_result(&id, "done")]));
    }
    let request = ChatRequest::new(all, ChatOptions::default());
    let body = client_of(&Server::default()).prepare(&request).unwrap();
    assert_eq!(body["messages"].as_array().unwrap().len(), 30_000);
    assert!(start.elapsed() < Duration::from_secs(15));
}

/// A person can forbid it for all clients of a process.
#[test]
fn the_name_of_the_product_goes_out_when_nobody_forbids_it() {
    for (switch, is_named) in [("", true), ("false", true), ("true", false), ("1", false)] {
        let environment = Environment::empty().with("AGENT_FRAMEWORK_USER_AGENT_DISABLED", switch);
        let server = Server::whole(test_answer());
        let transport = server.clone();
        let client = builder().environment(environment).model("m");
        let client = client.connect_with(move |_| Ok(transport)).build().unwrap();
        let request =
            hello(ChatOptions::default()).with_delivery(agent_framework_core::Delivery::Whole);
        send(&client, request).unwrap();
        let headers = server.request().headers;
        assert_eq!(headers.contains_key("user-agent"), is_named, "{switch}");
    }
}

/// A call with an id of the provider and one of the framework, and its result.
fn call_and_result(id: &str, call_id: &str, tool: &str, text: &str) -> [Content; 2] {
    let mut call = Content::function_call(call_id, tool, "{}");
    call.as_function_call_mut().unwrap().id = Some(id.to_owned());
    let mut result = Content::function_result(call_id, text);
    result.as_function_result_mut().unwrap().id = Some(id.to_owned());
    [call, result]
}

#[test]
fn a_result_has_the_name_of_its_own_call() {
    let [weather, sunny] = call_and_result("1", "x", "weather", "sunny");
    let [balance, hundred] = call_and_result("2", "x", "balance", "100");
    let sent = messages(vec![
        assistant(vec![weather, balance]),
        Message::tool(vec![hundred, sunny]),
    ]);
    let expected = [
        json!({"role": "tool", "content": "100", "tool_name": "balance"}),
        json!({"role": "tool", "content": "sunny", "tool_name": "weather"}),
    ];
    assert_eq!(sent[1..], expected);
}

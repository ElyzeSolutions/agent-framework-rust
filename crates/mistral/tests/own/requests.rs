//! What the client sends, and to which address.

use std::time::{Duration, Instant};

use agent_framework_core::types::{Content, ErrorKind, Message, Role};
use agent_framework_core::{ChatOptions, ChatRequest, Environment, ResponseFormat, ToolChoice};
use agent_framework_mistral::MistralChatClientBuilder;
use http::StatusCode;
use http::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use serde_json::{Value, json};

use crate::logs::logs_of;
use crate::service::{
    Answer, Server, assistant, body, builder, client_of, get_weather, hello, messages, open, say,
    send, stream_answer, with_tools,
};

#[test]
fn a_wrong_address_is_refused_without_repeating_it() {
    for url in [
        "api.mistral.ai",
        "https://user:se-cret@api.mistral.ai",
        "https://api.mistral.ai/?key=se-cret",
    ] {
        let error = builder().api_key("k").server_url(url).build().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(!error.message().contains("se-cret"));
    }
    let client = builder()
        .api_key("k")
        .server_url("https://eu.example/mistral/");
    let client = client
        .connect_with(|_| Ok(Server::default()))
        .build()
        .unwrap();
    assert_eq!(client.service_url(), "https://eu.example/mistral");
}

/// The value of the header with the login.
fn login(builder: MistralChatClientBuilder) -> HeaderValue {
    let server = Server::new([stream_answer([])]);
    let transport = server.clone();
    let client = builder
        .connect_with(move |_| Ok(transport))
        .build()
        .unwrap();
    send(&client, hello(ChatOptions::default())).unwrap();
    server.request().headers[AUTHORIZATION].clone()
}

#[test]
fn a_key_is_a_header_and_never_a_text_for_people() {
    let environment = Environment::empty().with("MISTRAL_API_KEY", "se-cret");
    let from_environment = || builder().environment(environment.clone());
    let key = login(from_environment());
    assert_eq!(key, "Bearer se-cret");
    assert!(key.is_sensitive());
    assert_eq!(login(from_environment().api_key("other")), "Bearer other");
    let own = HeaderMap::from_iter([(AUTHORIZATION, HeaderValue::from_static("Basic x"))]);
    assert_eq!(login(builder().headers(own)), "Basic x");

    let ((), logs) = logs_of(|| {
        let server = Server::new([Answer::Body(StatusCode::UNAUTHORIZED, "no".into())]);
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
fn an_option_that_would_do_nothing_is_refused() {
    let user = ChatOptions {
        user: Some("u".into()),
        ..ChatOptions::default()
    };
    for (name, options) in [
        ("user", user),
        ("safe_promt", open(json!({"safe_promt": true}))),
    ] {
        let error = body(options).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        assert!(error.message().contains(name));
    }
    let nothing = body(open(json!({"top_k": null}))).unwrap();
    assert_eq!(nothing.get("top_k"), None);
}

#[test]
fn only_allowed_tools_go_to_the_service() {
    let options = |names: &[&str]| ChatOptions {
        tool_choice: Some(ToolChoice::REQUIRED.only(names.iter().copied()).unwrap()),
        ..with_tools(vec![get_weather()])
    };
    let one = body(options(&["get_weather"])).unwrap();
    assert_eq!(one["tools"].as_array().unwrap().len(), 1);
    assert_eq!(one["tool_choice"], "required");
    // Mistral has no tool that the model could call.
    let error = body(options(&["other"])).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let free = ChatOptions {
        tool_choice: Some(ToolChoice::AUTO.only(["other"]).unwrap()),
        ..with_tools(vec![get_weather()])
    };
    assert_eq!(body(free).unwrap().get("tools"), None);
}

/// Mistral refuses a message without a text and a call.
#[test]
fn a_message_with_only_a_thought_is_left_out() {
    let sent = messages(vec![
        Message::user("one"),
        assistant(vec![Content::reasoning("Hm.")]),
        Message::user("two"),
    ]);
    let user = |text: &str| json!({"role": "user", "content": text});
    assert_eq!(sent, [user("one"), user("two")]);
}

/// Python makes the same ids, so a conversation can go on in the other language.
#[test]
fn an_id_of_another_provider_becomes_the_same_as_in_python() {
    for (id, expected) in [("call_abc-123-too-long", "826e107d2"), ("", "e3b0c4429")] {
        let sent = messages(vec![assistant(vec![Content::function_call(id, "f", "{}")])]);
        assert_eq!(sent[0]["tool_calls"][0]["id"], expected);
    }
}

#[test]
fn a_schema_can_stand_beside_its_type() {
    let format = json!({"type": "json_schema", "name": "x", "schema": {"type": "object"}});
    let Value::Object(format) = format else {
        panic!("a map");
    };
    let options = ChatOptions {
        response_format: Some(ResponseFormat::Other(format)),
        ..ChatOptions::default()
    };
    let expected = json!({"name": "x", "schema": {"type": "object"}});
    let sent = &body(options).unwrap()["response_format"];
    assert_eq!(
        *sent,
        json!({"type": "json_schema", "json_schema": expected})
    );
}

#[test]
fn a_file_that_mistral_does_not_get_is_in_the_log_without_its_address() {
    let sound = Content::uri("https://example.com/a.mp3?sig=1", Some("audio/mpeg")).unwrap();
    let message = Message::new("user".into(), vec![Content::text("Listen"), sound]);
    let (sent, logs) = logs_of(|| messages(vec![message]));
    assert_eq!(sent, [json!({"role": "user", "content": "Listen"})]);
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
    let body = client_of(&Server::whole(say("x")))
        .prepare(&request)
        .unwrap();
    assert_eq!(body["messages"].as_array().unwrap().len(), 30_000);
    assert!(start.elapsed() < Duration::from_secs(15));
}

/// A person can forbid it for all clients of a process.
#[test]
fn the_name_of_the_product_goes_out_when_nobody_forbids_it() {
    for (switch, is_named) in [("", true), ("false", true), ("true", false), ("1", false)] {
        let environment = Environment::empty().with("AGENT_FRAMEWORK_USER_AGENT_DISABLED", switch);
        let server = Server::whole(say("x"));
        let transport = server.clone();
        let client = builder().environment(environment).api_key("k");
        let client = client.connect_with(move |_| Ok(transport)).build().unwrap();
        let request =
            hello(ChatOptions::default()).with_delivery(agent_framework_core::Delivery::Whole);
        send(&client, request).unwrap();
        let headers = server.request().headers;
        assert_eq!(headers.contains_key("user-agent"), is_named, "{switch}");
    }
}

/// Mistral refuses a request when the results do not follow directly behind their calls.
#[test]
fn calls_in_several_messages_go_out_as_one() {
    let ids = ["aaaaaaaa1", "aaaaaaaa2"];
    let call = |id: &str| assistant(vec![Content::function_call(id, "look", "{}")]);
    let result = |id: &str| Message::tool(vec![Content::function_result(id, "found")]);
    let sent = |between: Vec<Message>| {
        let mut all = vec![Message::user("Look."), call(ids[0])];
        all.extend(between);
        all.extend([call(ids[1]), result(ids[0]), result(ids[1])]);
        all.extend(["Done.", "Really."].map(Message::assistant));
        messages(all)
    };
    for (between, text) in [
        (vec![], Value::Null),
        (vec![Message::assistant("One more.")], json!("One more.")),
        (
            ["One", "more."].map(Message::assistant).to_vec(),
            json!("One\nmore."),
        ),
    ] {
        let sent = sent(between);
        let roles: Vec<_> = sent.iter().map(|it| it["role"].as_str().unwrap()).collect();
        assert_eq!(
            roles,
            [
                "user",
                "assistant",
                "tool",
                "tool",
                "assistant",
                "assistant"
            ]
        );
        assert_eq!(sent[1]["content"], text);
        let calls = sent[1]["tool_calls"].as_array().unwrap();
        let called: Vec<_> = calls.iter().map(|call| &call["id"]).collect();
        assert_eq!(called, ids);
        assert_eq!([&sent[2], &sent[3]].map(|it| &it["tool_call_id"]), ids);
    }
}

/// Two open calls with one id of the provider. Only the framework id says which result is which.
fn same_id_twice(call_id: &str) -> Vec<Message> {
    let call = |own: &str, city: &str| {
        let arguments = json!({"city": city}).to_string();
        let mut call = Content::function_call(call_id, "weather", arguments);
        call.as_function_call_mut().unwrap().id = Some(own.to_owned());
        call
    };
    let result = |own: &str, text: &str| {
        let mut result = Content::function_result(call_id, text);
        result.as_function_result_mut().unwrap().id = Some(own.to_owned());
        Message::tool(vec![result])
    };
    let calls = Message::new(Role::ASSISTANT, vec![call("A", "Rome"), call("B", "Bern")]);
    vec![
        Message::user("?"),
        calls,
        result("B", "rain"),
        result("A", "sun"),
    ]
}

#[test]
fn a_result_goes_out_with_the_id_of_its_own_call() {
    for id in ["aaaaaaaa1", "call_of_another_service"] {
        let sent = messages(same_id_twice(id));
        let calls = &sent[1]["tool_calls"];
        assert_ne!(calls[0]["id"], calls[1]["id"]);
        assert_eq!(calls[1]["id"].as_str().unwrap().len(), 9);
        assert_eq!(sent[2]["content"], "rain");
        assert_eq!(sent[2]["tool_call_id"], calls[1]["id"]);
        assert_eq!(sent[3]["tool_call_id"], calls[0]["id"]);
        assert_eq!(messages(same_id_twice(id)), sent);
    }
}

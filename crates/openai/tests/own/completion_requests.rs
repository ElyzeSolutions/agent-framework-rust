//! Requests of the Chat Completions API that no test of Python has.

use agent_framework_core::transcript::{Entry, Origin};
use agent_framework_core::types::{
    Content, ContinuationToken, ErrorKind, HostedFile, Message, Role,
};
use agent_framework_core::{ChatOptions, ChatRequest, Instructions, ResponseFormat, Tool};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::completions::{body, body_of, client, part, written};
use crate::requests::{assistant, entries, hello, map, open, whole, with_tools};

fn schema() -> Value {
    json!({
        "type": "object",
        "required": ["city"],
        "properties": {"city": {"type": "string"}, "a": {"$ref": "#/$defs/a"}},
        "$defs": {"a": {"type": "object", "properties": {"z": {}, "b": {}}}},
    })
}

/// The service keeps the start of a request in a cache, so the same input must always give the same bytes.
#[test]
fn the_same_input_gives_the_same_bytes() {
    let mut options = with_tools(vec![
        Tool::declaration("one", "Finds it.", schema()),
        Tool::declaration("two", "Finds it.", schema()),
    ]);
    options.metadata = (0..20)
        .map(|number| (format!("key_{number}"), number.to_string().into()))
        .collect();
    options.instructions = Some("Be short.".into());
    let call = Content::function_call("call_1", "one", map(json!({"b": 1, "a": 2, "c": 3})));
    let messages = vec![Message::user("Where is it?"), assistant(vec![call])];
    let request = ChatRequest::new(messages, options);
    let bytes = |client: &agent_framework_openai::completions::OpenAiChatCompletionClient| {
        client.prepare(&request).unwrap().to_bytes().unwrap()
    };
    let own = client();
    let first = bytes(&own);
    for _ in 0..5 {
        assert_eq!(bytes(&own), first);
        assert_eq!(bytes(&client()), first);
    }
    let text = String::from_utf8(first).unwrap();
    let (tools, messages) = (text.find("\"tools\""), text.find("\"messages\""));
    assert!(tools < messages, "{text}");
}

fn cached(message: Message) -> Value {
    let mut entry = Entry::new(message, Origin::Input);
    entry.marks.cache_point = true;
    let end = Entry::new(Message::user("the end"), Origin::Input);
    let request = ChatRequest::new(entries([entry, end]), ChatOptions::default());
    client().prepare(&request).unwrap().messages.remove(0)
}

#[test]
fn a_cache_point_marks_the_last_part_of_an_input() {
    let mark = json!({"mode": "explicit"});
    for role in [Role::SYSTEM, Role::DEVELOPER, Role::USER] {
        let sent = cached(Message::new(role, vec![Content::text("rules")]));
        assert_eq!(
            sent["content"],
            json!([{"type": "text", "text": "rules", "prompt_cache_breakpoint": mark}])
        );
    }
    let result = Message::tool(vec![Content::function_result("c", "ok")]);
    assert_eq!(cached(result)["content"], "ok");
    assert_eq!(cached(Message::assistant("a"))["content"], "a");
}

/// Compaction leaves a message in the list, but the model must not see it.
#[test]
fn an_excluded_message_is_not_sent() {
    let mut hidden = Entry::new(Message::user("old"), Origin::Input);
    hidden.marks.exclude("too long");
    let shown = Entry::new(Message::user("new"), Origin::Input);
    let request = ChatRequest::new(entries([hidden, shown]), ChatOptions::default());
    let sent = client().prepare(&request).unwrap().messages;
    assert_eq!(sent, [json!({"role": "user", "content": "new"})]);
}

#[test]
fn instructions_with_a_mark_stay_one_message() {
    let parts = vec![
        json!({"type": "input_text", "text": "rules", "prompt_cache_breakpoint": {"mode": "explicit"}}),
        json!("more"),
    ];
    let options = ChatOptions {
        instructions: Some(Instructions::Parts(parts)),
        ..ChatOptions::default()
    };
    let mark = json!({"mode": "explicit"});
    assert_eq!(
        body_of(options)["messages"][0],
        json!({"role": "system", "content": [
            {"type": "text", "text": "rules", "prompt_cache_breakpoint": mark},
            {"type": "text", "text": "more"},
        ]})
    );
}

#[test]
fn an_extra_body_wins_over_the_fields_of_the_client() {
    let own = json!([{"role": "user", "content": "own"}]);
    let body = body(json!({
        "temperature": 0.1,
        "extra_body": {
            "temperature": 0.9,
            "messages": own,
            "tools": [{"type": "x"}],
            "stream": false,
        },
    }));
    assert_eq!(body["temperature"], 0.9);
    assert_eq!(body["messages"], own);
    assert_eq!(body["tools"], json!([{"type": "x"}]));
    // The client reads the answer as a stream, so it asks for one.
    assert_eq!(body["stream"], true);
}

#[test]
fn only_a_stream_has_options_for_a_stream() {
    let options = json!({"stream_options": {"include_obfuscation": false}});
    let streamed = body(options.clone());
    assert_eq!(
        streamed["stream_options"],
        json!({"include_obfuscation": false, "include_usage": true})
    );
    let request = whole(hello(open(options)));
    let whole = client().prepare(&request).unwrap().to_json().unwrap();
    assert_eq!(whole["stream"], false);
    assert!(whole.get("stream_options").is_none());
}

#[test]
fn a_token_of_another_api_is_an_error() {
    let options = ChatOptions {
        continuation_token: Some(ContinuationToken(map(json!({"response_id": "resp_1"})))),
        ..ChatOptions::default()
    };
    let error = client().prepare(&hello(options)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
}

#[test]
fn options_of_a_wrong_type_are_an_error() {
    for wrong in [
        json!({"messages": "hi"}),
        json!({"extra_body": [1]}),
        json!({"extra_body": {"messages": {}}}),
        json!({"response_format": "json"}),
        json!({"instructions": 5}),
    ] {
        let error = client().prepare(&hello(open(wrong.clone()))).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest, "{wrong}");
    }
}

/// .NET sends a file that the service has. Python leaves it out.
#[test]
fn a_file_of_the_service_goes_out_by_its_id() {
    let file = HostedFile {
        file_id: "file_1".into(),
        ..HostedFile::default()
    };
    assert_eq!(
        part(file.into()),
        Some(json!({"type": "file", "file": {"file_id": "file_1"}}))
    );
}

#[test]
fn a_file_that_is_not_sent_gives_a_warning() {
    let logs = Logs::start();
    let video = Content::uri("https://x.test/a.mp4", Some("video/mp4")).unwrap();
    assert_eq!(part(video), None);
    let [warning] = <[_; 1]>::try_from(logs.warnings()).unwrap();
    assert!(warning.contains("video/mp4"), "{warning}");
    assert!(!warning.contains("x.test"), "{warning}");
}

/// A log must not hold what a person wrote.
#[test]
fn a_body_shows_only_names_and_sizes() {
    let body = client().prepare(&hello(open(json!({"seed": 7})))).unwrap();
    let text = format!("{body:?}");
    assert!(
        text.contains("seed") && text.contains("messages: 1"),
        "{text}"
    );
    assert!(!text.contains("Hello") && !text.contains('7'), "{text}");
}

/// To close it would change what the program asks for, and the service refuses it open.
#[test]
fn a_strict_schema_with_an_open_object_is_an_error() {
    let detail = json!({"type": "object", "additionalProperties": true});
    let schema = json!({"type": "object", "properties": {"detail": detail}});
    let format = ResponseFormat::schema("Output", schema.clone());
    let ResponseFormat::JsonSchema(mut named) = format.clone() else {
        panic!("{format:?}")
    };
    let with = |format| ChatOptions {
        response_format: Some(format),
        ..ChatOptions::default()
    };
    let error = client().prepare(&hello(with(format))).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    let text = error.message();
    assert!(text.contains("'properties.detail'"), "{text}");

    // The program chose the other mode.
    named.strict = false;
    let sent = &body_of(with(ResponseFormat::JsonSchema(named)))["response_format"]["json_schema"];
    assert_eq!(sent["strict"], false);
    assert_eq!(sent["schema"], schema);
}

#[test]
fn a_result_goes_out_with_the_id_of_its_own_call() {
    let sent = written(&client(), &crate::input::same_id_twice("call_1"));
    let calls = &sent[1]["tool_calls"];
    assert_eq!(calls[0]["id"], "call_1");
    assert_ne!(calls[1]["id"], "call_1");
    assert_eq!(sent[2]["content"], "rain");
    assert_eq!(sent[2]["tool_call_id"], calls[1]["id"]);
    assert_eq!(sent[3]["tool_call_id"], calls[0]["id"]);
}

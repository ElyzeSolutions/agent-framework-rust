//! The messages of a conversation in the form of the service.

use std::time::{Duration, Instant};

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{ChatOptions, ChatRequest, ToolChoice};
use serde_json::{Value, json};

use crate::service::{assistant, conversation, fields, map, of, tool_result};

fn call(id: &str, name: &str) -> Content {
    Content::function_call(id, name, map(json!({"city": "Bern"})))
}

fn asked() -> Vec<Message> {
    vec![
        Message::user("The weather?"),
        assistant(vec![call("c1", "get_weather")]),
        tool_result("c1", "sunny"),
        Message::user("Thanks."),
    ]
}

/// The service refuses calls in the history of a request that names no tool.
#[test]
fn without_tools_the_request_names_the_tools_of_the_history() {
    let mut messages = asked();
    messages.push(assistant(vec![
        call("c2", "get_weather"),
        call("c3", "get_time"),
    ]));
    let tools = &fields(&of(messages))["toolConfig"]["tools"];
    let spec = |name: &str| json!({"toolSpec": {"name": name, "inputSchema": {"json": {"type": "object"}}}});
    assert_eq!(*tools, json!([spec("get_weather"), spec("get_time")]));
}

/// With the choice "none" the model must not call a tool. So the request has none, and the history goes out as text.
#[test]
fn without_a_choice_the_history_of_tools_is_text() {
    let options = ChatOptions {
        tool_choice: Some(ToolChoice::NONE),
        ..ChatOptions::default()
    };
    let fields = fields(&ChatRequest::new(asked(), options));
    assert!(!fields.contains_key("toolConfig"));
    let expected = json!([
        {"role": "user", "content": [{"text": "The weather?"}]},
        {"role": "assistant", "content": [{"text": "[Call of the tool get_weather: {\"city\":\"Bern\"}]"}]},
        {"role": "user", "content": [
            {"text": "[Result of the tool get_weather: sunny]"},
            {"text": "Thanks."},
        ]},
    ]);
    assert_eq!(fields["messages"], expected);
}

/// Another service can give ids that this one refuses.
#[test]
fn an_id_that_the_service_refuses_is_replaced_on_both_sides() {
    let long = "x".repeat(65);
    let messages = vec![
        Message::user("go"),
        assistant(vec![
            call("call|1", "a"),
            call(&long, "b"),
            call("good-1", "c"),
        ]),
        tool_result(&long, "2"),
        tool_result("call|1", "1"),
        tool_result("good-1", "3"),
    ];
    let sent = conversation(messages.clone());
    let ids = |message: &Value, kind: &str| -> Vec<Value> {
        let blocks = message["content"].as_array().unwrap().iter();
        blocks
            .map(|block| block[kind]["toolUseId"].clone())
            .collect()
    };
    let calls = ["tool-call-1", "tool-call-2", "good-1"];
    assert_eq!(ids(&sent[1], "toolUse"), calls);
    let results = ["tool-call-2", "tool-call-1", "good-1"];
    assert_eq!(ids(&sent[2], "toolResult"), results);
    assert_eq!(
        conversation(messages),
        sent,
        "the prompt cache needs the same bytes"
    );
}

#[test]
fn two_open_calls_with_one_id_become_two() {
    let sent = conversation(vec![
        assistant(vec![call("c1", "a"), call("c1", "b")]),
        tool_result("c1", "1"),
        tool_result("c1", "2"),
    ]);
    let id = |message: usize, block: usize, kind: &str| {
        sent[message]["content"][block][kind]["toolUseId"].clone()
    };
    for (block, expected) in ["c1", "tool-call-2"].into_iter().enumerate() {
        assert_eq!(id(0, block, "toolUse"), expected);
        assert_eq!(id(1, block, "toolResult"), expected);
    }
}

#[test]
fn neighbors_with_one_role_become_one_message() {
    let sent = conversation(vec![
        Message::user("one"),
        Message::user(" \n"),
        Message::user("two"),
        assistant(vec![Content::text("three"), call("c1", "a")]),
        assistant(vec![call("c2", "b")]),
        tool_result("c2", "4"),
        tool_result("c1", "5"),
    ]);
    assert_eq!(sent.len(), 3);
    assert_eq!(
        sent[0]["content"],
        json!([{"text": "one"}, {"text": "two"}])
    );
    assert_eq!(sent[1]["content"].as_array().unwrap().len(), 3);
    assert_eq!(sent[2]["content"].as_array().unwrap().len(), 2);
}

/// The service wants the results directly after the calls.
#[test]
fn a_result_that_comes_too_late_is_left_out() {
    let late = |between: Message| {
        let sent = conversation(vec![
            Message::user("go"),
            assistant(vec![call("c1", "a")]),
            between,
            tool_result("c1", "late"),
            Message::user("end"),
        ]);
        !Value::from(sent).to_string().contains("late")
    };
    assert!(late(Message::user("other")));
    let next = vec![
        Message::user("go"),
        assistant(vec![call("c1", "a")]),
        Message::user("other"),
        assistant(vec![call("c1", "a")]),
        tool_result("c1", "of the second call"),
    ];
    let sent = conversation(next);
    assert_eq!(sent[4]["content"][0]["toolResult"]["toolUseId"], "c1");
}

/// The service takes only an object as JSON.
#[test]
fn a_result_that_is_no_object_is_text() {
    let content = |result: &str| {
        let messages = vec![assistant(vec![call("c", "a")]), tool_result("c", result)];
        conversation(messages)[1]["content"][0]["toolResult"]["content"].clone()
    };
    for text in [
        "42",
        "12345678901234567890.10",
        "true",
        "null",
        "NaN",
        "{cut",
    ] {
        assert_eq!(content(text), json!([{"text": text}]));
    }
    let nested = json!([{"json": {"a": 1}}, {"text": "2"}, {"text": "b"}]);
    assert_eq!(content(r#"[{"a": 1}, [2, ["b"]]]"#), nested);
}

#[test]
fn a_mark_for_the_prompt_cache_goes_behind_its_message() {
    let point = json!({"cachePoint": {"type": "default"}});
    let mut request = of(vec![
        Message::system("rules"),
        Message::user("one"),
        Message::new(Role::USER, Vec::new()),
        Message::user("two"),
    ]);
    for entry in request.messages.entries_mut().iter_mut().take(3) {
        entry.marks.cache_point = true;
    }
    let fields = fields(&request);
    assert_eq!(fields["system"], json!([{"text": "rules"}, point]));
    let content = json!([{"text": "one"}, point, {"text": "two"}]);
    assert_eq!(fields["messages"][0]["content"], content);
}

/// The time grows with the length and not with its square.
#[test]
fn a_very_long_conversation_is_written_fast() {
    let round = |number: usize| {
        let id = format!("c{number}");
        [
            Message::user("question ".repeat(10)),
            assistant(vec![call(&id, "a")]),
            tool_result(&id, "answer"),
        ]
    };
    let messages: Vec<_> = (0..30_000).flat_map(round).collect();
    let start = Instant::now();
    assert_eq!(conversation(messages).len(), 60_001);
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn replacement_id_cannot_alias_an_open_call() {
    let sent = conversation(vec![
        Message::user("go"),
        assistant(vec![call("tool-call-2", "a"), call("other|2", "b")]),
        tool_result("other|2", "second"),
        tool_result("tool-call-2", "first"),
    ]);
    let calls = &sent[1]["content"];
    let results = &sent[2]["content"];
    assert_ne!(
        calls[0]["toolUse"]["toolUseId"],
        calls[1]["toolUse"]["toolUseId"]
    );
    assert_eq!(
        calls[1]["toolUse"]["toolUseId"],
        results[0]["toolResult"]["toolUseId"]
    );
}

/// The new id has to miss each open call, and the next request must have it again.
#[test]
fn a_new_id_misses_all_open_calls_and_stays() {
    let ids = [
        "tool-call-4",
        "tool-call-4-2",
        "tool-call-4-3",
        "a|b",
        "a|c",
    ];
    let calls = || assistant(ids.iter().map(|id| call(id, "a")).collect());
    let mut messages = vec![Message::user("go"), calls()];
    messages.extend(ids.iter().map(|id| tool_result(id, id)));
    let sent = conversation(messages.clone());
    let sent_ids = |blocks: &Value, kind: &str| -> Vec<String> {
        let blocks = blocks.as_array().unwrap().iter();
        let id = |block: &Value| block[kind]["toolUseId"].as_str().unwrap().to_owned();
        blocks.map(id).collect()
    };
    let calls_sent = sent_ids(&sent[1]["content"], "toolUse");
    let expected = [
        "tool-call-4",
        "tool-call-4-2",
        "tool-call-4-3",
        "tool-call-4-4",
        "tool-call-5",
    ];
    assert_eq!(calls_sent, expected);
    assert_eq!(sent_ids(&sent[2]["content"], "toolResult"), expected);
    messages.extend([Message::assistant("done"), Message::user("more"), calls()]);
    messages.extend(ids.iter().map(|id| tool_result(id, id)));
    assert_eq!(conversation(messages)[..3], sent[..3]);
}

/// The framework id of a result says to which call it belongs, also when the results come in another order.
#[test]
fn a_result_finds_the_call_with_its_framework_id() {
    let named = |id: &str, mut content: Content| {
        if let Some(call) = content.as_function_call_mut() {
            call.id = Some(id.to_owned());
        } else if let Some(result) = content.as_function_result_mut() {
            result.id = Some(id.to_owned());
        }
        content
    };
    let messages = || {
        vec![
            Message::user("go"),
            assistant(vec![named("A", call("p", "a")), named("B", call("p", "b"))]),
            Message::new(
                Role::TOOL,
                vec![
                    named("B", Content::function_result("p", "of b")),
                    named("A", Content::function_result("p", "of a")),
                ],
            ),
        ]
    };
    let sent = conversation(messages());
    let ids = [0, 1].map(|n| sent[1]["content"][n]["toolUse"]["toolUseId"].clone());
    let results = [0, 1].map(|n| sent[2]["content"][n]["toolResult"].clone());
    assert_eq!(results[0]["content"], json!([{"text": "of b"}]));
    assert_eq!(results[0]["toolUseId"], ids[1]);
    assert_eq!(results[1]["toolUseId"], ids[0]);
    let options = ChatOptions {
        tool_choice: Some(ToolChoice::NONE),
        ..ChatOptions::default()
    };
    let as_text = &fields(&ChatRequest::new(messages(), options))["messages"][2]["content"];
    assert_eq!(as_text[0]["text"], "[Result of the tool b: of b]");
    assert_eq!(as_text[1]["text"], "[Result of the tool a: of a]");
}

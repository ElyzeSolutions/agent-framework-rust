//! Contents and instructions in a form that only this version has.

use agent_framework_core::transcript::{Entry, Origin};
use agent_framework_core::types::Message;
use agent_framework_core::types::{
    Content, ErrorKind, FunctionCall, FunctionResult, OtherContent, Phase, Raw, Role,
};
use agent_framework_core::{ChatOptions, ChatRequest, Instructions};
use serde_json::{Value, json};

use crate::requests::{
    NOTHING, assistant, body, body_of, continued, entries, map, open, stateless, stored, types,
};

fn parts() -> Instructions {
    let marked = json!({
        "type": "input_text",
        "text": "Long rules.",
        "prompt_cache_breakpoint": {"mode": "explicit"},
    });
    Instructions::Parts(vec![marked, json!("Today is Monday.")])
}

/// Only a message can have a mark for the cache.
#[test]
fn instructions_with_parts_are_the_first_message() {
    let sent = body_of(ChatOptions {
        instructions: Some(parts()),
        ..ChatOptions::default()
    });
    assert!(sent.get("instructions").is_none());
    let Instructions::Parts(expected) = parts() else {
        unreachable!()
    };
    assert_eq!(
        sent["input"][0],
        json!({
            "type": "message",
            "role": "developer",
            "content": [expected[0], {"type": "input_text", "text": "Today is Monday."}],
        })
    );
    assert_eq!(sent["input"][1]["role"], "user");
}

/// The service would keep the message, and the conversation would get one more with each request.
#[test]
fn instructions_with_parts_are_a_text_in_a_stored_conversation() {
    let sent = body_of(ChatOptions {
        instructions: Some(parts()),
        ..stored()
    });
    assert_eq!(sent["instructions"], "Long rules.\nToday is Monday.");
    assert_eq!(sent["input"].as_array().unwrap().len(), 1);
}

/// The service refuses both, and only the program knows which one it wants.
#[test]
fn a_request_continues_a_conversation_or_an_answer_and_never_both() {
    let options = |id: Option<&str>, extra: Value| ChatOptions {
        conversation_id: id.map(str::to_owned),
        ..open(extra)
    };
    let previous = "resp_1";
    for (id, extra) in [
        (Some("conv_1"), json!({"previous_response_id": previous})),
        (Some(previous), json!({"conversation": {"id": "conv_1"}})),
        (
            Some("conv_1"),
            json!({"extra_body": {"previous_response_id": previous}}),
        ),
        (Some("conv_1"), json!({"conversation": "conv_2"})),
        (
            None,
            json!({"conversation": "conv_1", "previous_response_id": previous}),
        ),
    ] {
        let request = crate::requests::hello(options(id, extra.clone()));
        let error = crate::requests::client().prepare(&request).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest, "{extra}");
        assert!(error.message().contains("Set only one of"), "{error}");
    }
    // In a run, `conversation_id` names the newest answer or the same conversation again.
    let sent = body_of(options(
        Some("resp_2"),
        json!({"previous_response_id": previous}),
    ));
    assert_eq!(sent["previous_response_id"], "resp_2");
    for same in [json!("conv_1"), json!({"id": "conv_1"}), json!(null)] {
        let extra = json!({"conversation": same, "previous_response_id": null});
        let sent = body_of(options(Some("conv_1"), extra));
        assert_eq!(sent["conversation"], "conv_1");
        assert!(sent.get("previous_response_id").is_none());
    }
}

/// The service made these items. It can only understand them in the same form.
#[test]
fn an_item_that_the_framework_does_not_know_goes_back_as_it_came() {
    let item = json!({"type": "future_call", "id": "x_1", "payload": {"a": 1}});
    let unknown = || {
        Content::from(OtherContent {
            type_name: "future_call".into(),
            ..OtherContent::default()
        })
    };
    let mut live = unknown();
    live.raw = Raw::new(item.clone());
    let saved = unknown().with_property("openai", json!({"item": item}));
    for content in [live, saved] {
        let messages = [assistant(vec![content])];
        assert_eq!(json!(stateless(&messages)), json!([item]));
        assert_eq!(continued(&messages), NOTHING);
    }
    assert_eq!(stateless(&[assistant(vec![unknown()])]), NOTHING);
}

fn hosted_call(name: &str, arguments: &str, facts: Value) -> Content {
    let call = FunctionCall {
        hosted: true,
        status: Some("completed".into()),
        ..FunctionCall::new("call_1", name, arguments)
    };
    Content::from(call).with_property("openai", facts)
}

#[test]
fn a_custom_tool_of_the_service_keeps_its_input() {
    let facts = json!({"item_type": "custom_tool_call", "item_id": "ctc_1", "namespace": "crm"});
    let call = hosted_call("query", "SELECT 1", facts);
    assert_eq!(
        json!(stateless(&[assistant(vec![call])])),
        json!([{
            "type": "custom_tool_call",
            "id": "ctc_1",
            "call_id": "call_1",
            "status": "completed",
            "name": "query",
            "input": "SELECT 1",
            "namespace": "crm",
        }])
    );
}

#[test]
fn a_search_for_tools_keeps_its_form() {
    let facts = json!({"item_type": "tool_search_call", "item_id": "ts_1", "execution": "server"});
    let call = hosted_call("tool_search", r#"{"paths": ["crm"]}"#, facts);
    assert_eq!(
        json!(stateless(&[assistant(vec![call])])),
        json!([{
            "type": "tool_search_call",
            "id": "ts_1",
            "call_id": "call_1",
            "status": "completed",
            "arguments": {"paths": ["crm"]},
            "execution": "server",
        }])
    );
}

#[test]
fn a_call_in_a_namespace_names_it() {
    let call = Content::function_call("call_1", "find", "{}");
    let call = call.with_property("openai", json!({"namespace": "crm"}));
    let input = stateless(&[assistant(vec![call])]);
    assert_eq!(input[0]["namespace"], "crm");
}

/// The service accepts only a text here. Python sends the object.
#[test]
fn arguments_are_always_a_text() {
    let with = |arguments| {
        let call = FunctionCall {
            arguments,
            ..FunctionCall::new("call_1", "find", "")
        };
        let input = stateless(&[assistant(vec![call.into()])]);
        input[0]["arguments"].as_str().unwrap().to_owned()
    };
    assert_eq!(with(None), "{}");
    assert_eq!(
        with(Some(map(json!({"a": "ü"})).into())),
        r#"{"a": "\u00fc"}"#
    );
}

#[test]
fn a_message_that_compaction_left_out_is_not_sent() {
    let thought = Content::from_json(map(json!({
        "type": "text_reasoning",
        "id": "rs_1",
        "text": "thinking",
        "protected_data": "secret",
    })));
    let asked = Content::search_call("fs_1", "file_search", map(json!({"queries": ["a"]})));
    let found = Content::search_result("fs_1", "file_search", json!({"results": []}));
    let mut list = entries(
        [
            Message::user("older turn"),
            assistant(vec![thought.unwrap()]),
            assistant(vec![asked]),
            assistant(vec![found]),
            Message::user("next turn"),
        ]
        .map(|message| Entry::new(message, Origin::Input)),
    );
    list.entries_mut()[0].marks.exclude("window");
    let sent = body(&ChatRequest::new(list, ChatOptions::default()));
    let input = sent["input"].as_array().unwrap();
    assert_eq!(types(input), ["reasoning", "file_search_call", "message"]);
}

/// Ten times the messages must not take a hundred times the work.
#[test]
fn a_long_conversation_takes_linear_time() {
    let turn = |number: usize| {
        let id = format!("call_{number}");
        [
            Message::user("question"),
            assistant(vec![Content::function_call(&id, "find", "{}")]),
            Message::tool(vec![Content::function_result(&id, "found")]),
            assistant(vec![
                Content::mcp_call(format!("mcp_{number}"), "docs", "find", "{}"),
                Content::mcp_result(format!("mcp_{number}"), "found"),
                Content::text("answer"),
            ]),
        ]
    };
    let time = |turns: usize| {
        let messages: Vec<_> = (0..turns).flat_map(turn).collect();
        let start = std::time::Instant::now();
        assert_eq!(stateless(&messages).len(), turns * 5);
        start.elapsed()
    };
    time(100);
    let (short, long) = (time(500), time(10_000));
    assert!(long < short * 200, "{short:?} and {long:?}");
}

/// The service wants to see it again with each text of the model.
#[test]
fn the_phase_of_a_text_goes_back() {
    let mut message = Message::assistant("I look at the files.");
    assert!(stateless(&[message.clone()])[0].get("phase").is_none());
    message.set_phase(&Phase::COMMENTARY);
    assert_eq!(stateless(&[message.clone()])[0]["phase"], "commentary");
    message.role = Role::USER;
    assert!(stateless(&[message])[0].get("phase").is_none());
}

/// The service takes a list only when each entry is an input. Python sends every list, and the request fails.
#[test]
fn a_list_of_data_is_a_text() {
    let output = |value: Value| {
        let result = Content::from(FunctionResult {
            result: Some(value),
            ..FunctionResult::new("call_1", Vec::new())
        });
        stateless(&[Message::tool(vec![result])])[0]["output"].clone()
    };
    let parts = json!([{"type": "input_text", "text": "a"}]);
    assert_eq!(output(parts.clone()), parts);
    assert_eq!(output(json!([1, "ü"])), r#"[1, "\u00fc"]"#);
    assert!(output(json!([{"type": "city", "a": 1}])).is_string());
}

/// No program ends with such a code, so it counts as absent.
#[test]
fn an_exit_code_that_is_too_large_is_none() {
    for (code, expected) in [(json!(1e300), 0), (json!(u64::MAX), 0), (json!(3.0), 3)] {
        let result = Content::from(FunctionResult {
            result: Some(json!({"stdout": "", "exit_code": code})),
            ..FunctionResult::new("sh_1", Vec::new())
        });
        let result =
            result.with_property("openai", json!({"shell_output_type": "shell_call_output"}));
        let output = stateless(&[Message::tool(vec![result])])[0]["output"].clone();
        assert_eq!(output[0]["outcome"]["exit_code"], expected, "{code}");
    }
}

/// A tool that says nothing about an output did not print the word for nothing. Python sends `None`.
#[test]
fn a_shell_output_of_null_is_empty() {
    let result = Content::from(FunctionResult {
        result: Some(json!({"stdout": null, "stderr": null, "exit_code": 2})),
        ..FunctionResult::new("sh_1", Vec::new())
    });
    let result = result.with_property("openai", json!({"shell_output_type": "shell_call_output"}));
    let expected =
        json!([{"stdout": "", "stderr": "", "outcome": {"type": "exit", "exit_code": 2}}]);
    assert_eq!(
        stateless(&[Message::tool(vec![result])])[0]["output"],
        expected
    );
}

/// Two open calls with one id of the provider. Only the framework id says which result is which.
pub fn same_id_twice(call_id: &str) -> Vec<Message> {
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
    let sent = stateless(&same_id_twice("call_1"));
    let of = |place: usize, field: &str| sent[place][field].clone();
    assert_eq!(of(1, "call_id"), "call_1");
    assert_ne!(of(2, "call_id"), "call_1");
    assert_ne!(of(1, "id"), of(2, "id"));
    assert_eq!(of(3, "output"), "rain");
    assert_eq!(of(3, "call_id"), of(2, "call_id"));
    assert_eq!(of(4, "call_id"), of(1, "call_id"));
}

/// The service has the calls, and it knows only its own ids.
#[test]
fn a_result_for_a_stored_conversation_keeps_the_id_of_the_service() {
    let sent = continued(&same_id_twice("call_1"));
    let ids = sent.iter().filter_map(|item| item.get("call_id"));
    assert_eq!(ids.collect::<Vec<_>>(), ["call_1", "call_1"]);
}

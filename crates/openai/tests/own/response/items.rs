//! Items of an answer in forms that the tests of Python do not show.

use std::sync::Arc;

use agent_framework_core::types::{
    Arguments, ChatResponse, ChatResponseUpdate, Content, ContentKind, OperationState, Result,
};
use agent_framework_openai::response::{AnswerHook, RawJson};
use serde_json::{Value, json};

use crate::answers::{
    added, answer, contents, context, delta, done, only, props, read, stream, stream_with, to_json,
    types, whole_part, with_local_shell,
};

/// Without its namespace the service does not find a function that it loaded later.
#[test]
fn a_function_call_keeps_its_namespace() {
    let item = json!({
        "type": "function_call",
        "id": "fc_1",
        "call_id": "call_1",
        "name": "get_orders",
        "namespace": "crm",
        "arguments": "{}",
    });
    let whole = contents(json!([item]));
    let streamed = stream(&[
        added(&item),
        delta("function_call_arguments", "fc_1", "{"),
        whole_part("function_call_arguments", "fc_1", "arguments", "{}"),
        done(&item),
    ])
    .contents();
    for contents in [whole, streamed] {
        let content = only(&contents);
        assert_eq!(content.additional_properties["openai"]["namespace"], "crm");
        let call = content.as_function_call().unwrap();
        assert_eq!(call.arguments, Some(Arguments::Text("{}".into())));
    }
}

/// The service searches for tools itself, and then neither item has a `call_id`.
#[test]
fn a_search_for_tools_has_its_result() {
    let tools = json!([{"type": "function", "name": "get_orders", "defer_loading": true}]);
    let call = json!({
        "type": "tool_search_call",
        "id": "tsc_1",
        "call_id": null,
        "arguments": {"paths": ["crm"]},
        "execution": "server",
        "status": "completed",
    });
    let output = json!({
        "type": "tool_search_output",
        "id": "tso_1",
        "call_id": null,
        "tools": tools,
        "execution": "server",
        "status": "completed",
    });
    let whole = contents(json!([call, output]));
    let streamed = stream(&[added(&call), done(&call), added(&output), done(&output)]).contents();
    for contents in [whole, streamed] {
        assert_eq!(types(&contents), ["function_call", "function_result"]);
        let call = contents[0].as_function_call().unwrap();
        assert!(call.informational_only && call.hosted);
        let result = contents[1].as_function_result().unwrap();
        assert_eq!(result.call_id, call.call_id);
        assert_eq!(result.call_id, "tsc_1");
        assert_eq!(result.result.as_ref(), Some(&tools));
        let item_type = &contents[1].additional_properties["openai"]["item_type"];
        assert_eq!(item_type, "tool_search_output");
    }
}

/// The service sends `null` for a state that it does not give.
#[test]
fn a_reasoning_item_can_have_no_state() {
    let item = json!({
        "type": "reasoning",
        "id": "rs_1",
        "status": null,
        "summary": [],
        "encrypted_content": "sig",
    });
    let contents = contents(json!([item]));
    let reasoning = only(&contents).as_reasoning().unwrap();
    assert_eq!(reasoning.status, None);
    assert_eq!(reasoning.text.as_deref(), Some(""));
    assert_eq!(reasoning.protected_data.as_deref(), Some("sig"));
}

#[test]
fn a_whole_reasoning_has_its_signature_one_time() {
    let contents = contents(json!([{
        "type": "reasoning",
        "id": "rs_1",
        "content": [{"type": "reasoning_text", "text": "Thinking"}],
        "summary": [
            {"type": "summary_text", "text": "First"},
            {"type": "summary_text", "text": "Second"},
        ],
        "encrypted_content": "sig",
    }]));
    let found: Vec<_> = contents
        .iter()
        .map(|content| {
            let reasoning = content.as_reasoning().unwrap();
            (
                reasoning.text.as_deref().unwrap(),
                reasoning.protected_data.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [("Thinking", Some("sig")), ("First", None), ("Second", None)]
    );
    assert_eq!(
        props(&contents[2]),
        json!({"openai": {"item_id": "rs_1", "summary_index": 1}})
    );
}

/// The events of one text say that they belong together, also when a reasoning comes between them.
#[test]
fn two_texts_of_one_message_stay_two_contents() {
    let part = |index: u32, text: &str| {
        let mut event = delta("output_text", "msg_1", text);
        event["content_index"] = json!(index);
        event
    };
    let contents = stream(&[part(0, "a"), part(1, "x"), part(0, "b"), part(1, "y")]).contents();
    let texts: Vec<_> = contents.iter().map(|it| it.as_text().unwrap()).collect();
    assert_eq!(texts, ["ab", "xy"]);
}

#[test]
fn the_probabilities_of_a_streamed_text_are_all_there_and_not_two_times() {
    let with_logprobs = |mut event: Value, tokens: Value| {
        event["logprobs"] = tokens;
        event
    };
    let one = json!({"token": "hel", "logprob": -0.1});
    let two = json!({"token": "lo", "logprob": -0.2});
    let other = json!({"token": "bye", "logprob": -0.3});
    let read = stream(&[
        with_logprobs(delta("output_text", "msg_1", "hel"), json!([one])),
        with_logprobs(delta("output_text", "msg_1", "lo"), json!([two])),
        with_logprobs(
            whole_part("output_text", "msg_1", "text", "hello"),
            json!([one, two]),
        ),
        with_logprobs(delta("output_text", "msg_2", "bye"), json!([other])),
        whole_part("output_text", "msg_2", "text", "bye"),
    ]);
    let answer = read.answer();
    let found: Vec<_> = answer
        .messages
        .iter()
        .map(|message| {
            let props = &message.contents[0].additional_properties;
            assert_eq!(props["openai"]["logprobs"], props["logprobs"]);
            (message.text(), props["logprobs"].clone())
        })
        .collect();
    assert_eq!(
        found,
        [
            ("hello".to_owned(), json!([one, two])),
            ("bye".to_owned(), json!([other])),
        ]
    );
}

#[test]
fn a_failed_mcp_call_keeps_its_error() {
    let item = json!({
        "type": "mcp_call",
        "id": "mcp_1",
        "name": "search",
        "server_label": "docs",
        "arguments": r#"{"q":"x"}"#,
        "output": null,
        "error": {"type": "http_error", "code": 500, "message": "Down"},
    });
    let contents = stream(&[done(&item)]).contents();
    let content = only(&contents);
    assert_eq!(content.kind.type_name(), "mcp_server_tool_result");
    let raw = content.raw.get::<Value>().unwrap();
    assert_eq!(raw["error"]["message"], "Down");
}

/// The service starts an MCP call without its arguments.
#[test]
fn a_streamed_mcp_call_gets_its_arguments_at_the_end() {
    let item = |arguments: &str, output: Value| {
        json!({
            "type": "mcp_call",
            "id": "mcp_1",
            "name": "search",
            "server_label": "docs",
            "arguments": arguments,
            "output": output,
        })
    };
    let contents = stream(&[
        added(&item("", json!(null))),
        done(&item(r#"{"q":"x"}"#, json!("found"))),
    ])
    .contents();
    let ContentKind::McpCall(call) = &contents[0].kind else {
        panic!("{contents:?}")
    };
    assert_eq!(call.arguments, Some(Arguments::Text(r#"{"q":"x"}"#.into())));
}

/// The first element is the mark of the service, the second one is what Python makes of it.
#[test]
fn a_local_shell_command_is_quoted_for_a_shell() {
    let item = json!({
        "type": "local_shell_call",
        "id": "lsh_1",
        "call_id": "call_1",
        "action": {"command": ["echo", "it's", "a b", "", "x=1"]},
        "status": "completed",
    });
    let answer = read(&answer(json!([item])), &with_local_shell()).unwrap();
    let content = only(&answer.messages[0].contents);
    let call = content.as_function_call().unwrap();
    let expected = r#"{"command": "echo 'it'\"'\"'s' 'a b' '' x=1"}"#;
    assert_eq!(call.arguments, Some(Arguments::Text(expected.into())));
}

#[test]
fn a_queued_answer_can_be_asked_for_later() {
    let queued = json!({
        "type": "response.queued",
        "response": {"id": "resp_1", "status": "queued"},
    });
    let read = stream(&[queued]);
    let token = read.updates[0].continuation_token.as_ref().unwrap();
    assert_eq!(token.0["response_id"], "resp_1");
    assert_eq!(
        read.updates[0].operation_state,
        Some(OperationState::InProgress)
    );
}

#[test]
fn an_answer_that_is_not_kept_has_no_conversation() {
    let created = json!({
        "type": "response.created",
        "response": {"id": "resp_1", "status": "in_progress", "store": false},
    });
    let read = stream(&[created]);
    assert_eq!(read.updates[0].conversation_id, None);
    assert_eq!(read.updates[0].response_id.as_deref(), Some("resp_1"));
}

#[test]
fn unknown_items_parts_and_events_never_fail_an_answer() {
    let output = json!([
        {"type": "item_of_tomorrow", "id": "x_1", "data": [1, 2]},
        {"id": "x_2"},
        "a text",
        null,
        {"type": "message", "id": "msg_1", "content": [
            {"type": "part_of_tomorrow", "text": 5},
            {"type": "output_text", "text": "Hello", "annotations": null},
        ]},
        {"type": "function_call", "id": 5, "call_id": null, "name": ["x"]},
        {"type": "reasoning", "content": "x", "summary": {}},
        {"type": "web_search_call"},
        {"type": "shell_call", "action": "ls"},
        {"type": "mcp_call", "arguments": 5, "output": 7},
        {"type": "code_interpreter_call", "outputs": [1, {"type": "image", "url": "?"}]},
        {"type": "image_generation_call", "result": "not base64!"},
    ]);
    let whole = read(&answer(output.clone()), &with_local_shell()).unwrap();
    assert_eq!(whole.text(), "Hello");

    let items = output.as_array().unwrap();
    let mut events: Vec<_> = items.iter().flat_map(|it| [added(it), done(it)]).collect();
    for kind in ["output_text", "function_call_arguments", "reasoning_text"] {
        events.push(json!({"type": format!("response.{kind}.delta"), "delta": null}));
    }
    events.push(json!({"type": "response.content_part.added"}));
    events.push(json!({"type": "response.output_item.done"}));
    events.push(json!({"type": "response.output_text.annotation.added", "annotation": 5}));
    events.push(json!({"type": "event.of.tomorrow"}));
    events.push(json!({}));
    let read = stream_with(&events, with_local_shell());
    assert_eq!(read.answer().text(), "Hello");
}

/// Its fields can have any name, so they are not fields of the content. The next request sends the item back as it came.
#[test]
fn an_unknown_item_keeps_its_place() {
    let message = |id: &str, text: &str| {
        let part = json!({"type": "output_text", "text": text});
        json!({"type": "message", "id": id, "role": "assistant", "content": [part]})
    };
    // The second name is one of a content.
    for (kind, name) in [("future_action", "future_action"), ("text", "openai_text")] {
        let item = json!({"type": kind, "id": "a", "value": 17, "exception": "e", "text": null});
        let whole = contents(json!([message("", "before"), item, message("", "after")]));
        let streamed = stream(&[
            delta("output_text", "m", "before"),
            added(&item),
            done(&item),
            delta("output_text", "m", "after"),
        ]);
        for contents in [whole, streamed.contents()] {
            assert_eq!(types(&contents), ["text", name, "text"]);
            assert_eq!(contents[0].as_text(), Some("before"));
            assert_eq!(contents[1].additional_properties["openai"]["item"], item);
            assert_eq!(contents[1].raw.get::<Value>(), Some(&item));
            // A store keeps it too, and the service gets it again.
            let saved = serde_json::to_string(&contents[1]).unwrap();
            let restored: Content = serde_json::from_str(&saved).unwrap();
            assert_eq!(restored, contents[1]);
            for content in [&contents[1], &restored] {
                let messages = [crate::requests::assistant(vec![content.clone()])];
                assert_eq!(json!(crate::requests::stateless(&messages)), json!([item]));
            }
        }
    }
}

#[test]
fn an_unknown_part_of_a_message_keeps_its_place() {
    let part = json!({"type": "output_sound", "data": "AAAA"});
    let text = |text: &str| json!({"type": "output_text", "text": text});
    let item = json!({
        "type": "message",
        "id": "m",
        "content": [text("before"), part, text("after")],
    });
    let event = |step: &str| {
        let kind = format!("response.content_part.{step}");
        json!({"type": kind, "item_id": "m", "output_index": 0, "content_index": 1, "part": part})
    };
    let mut after = delta("output_text", "m", "after");
    after["content_index"] = json!(2);
    let streamed = stream(&[
        added(&item),
        delta("output_text", "m", "before"),
        event("added"),
        event("done"),
        after,
        done(&item),
    ]);
    for contents in [contents(json!([item])), streamed.contents()] {
        assert_eq!(types(&contents), ["text", "output_sound", "text"]);
        assert_eq!(contents[1].additional_properties["openai"]["part"], part);
        // It is no item, so a request leaves it out.
        let messages = [crate::requests::assistant(vec![contents[1].clone()])];
        assert_eq!(
            crate::requests::stateless(&messages),
            crate::requests::NOTHING
        );
    }
}

/// The service can show an item two times and leave its id out.
#[test]
fn a_result_without_an_item_id_appears_once() {
    let result = |id: Option<&str>, call_id: &str| {
        let mut item =
            json!({"type": "function_call_output", "call_id": call_id, "output": "paid"});
        if let Some(id) = id {
            item["id"] = json!(id);
        }
        item
    };
    let at = |place: Option<i64>, mut event: Value| {
        event["output_index"] = json!(place);
        event
    };
    let count = |events: &[Value]| stream(events).contents().len();
    let pair =
        |place, first: &Value, second: &Value| [at(place, added(first)), at(place, done(second))];
    let (none, named) = (result(None, "c"), result(Some("x"), "c"));
    for place in [None, Some(3)] {
        for (first, second) in [(&none, &none), (&named, &none), (&none, &named)] {
            assert_eq!(count(&pair(place, first, second)), 1, "{first} {second}");
        }
    }
    // Two results stay two: another place, another call or another id.
    let twice = |first: [Value; 2], second: [Value; 2]| count(&[first, second].concat());
    let one = || pair(Some(0), &none, &none);
    assert_eq!(twice(one(), pair(Some(1), &none, &none)), 2);
    let other = result(None, "d");
    assert_eq!(twice(one(), pair(Some(0), &other, &other)), 2);
    let other = result(Some("y"), "c");
    let first = pair(Some(0), &named, &named);
    assert_eq!(twice(first, pair(Some(0), &other, &other)), 2);
}

#[test]
fn a_citation_without_a_message_id_appears_once() {
    let note = |url: &str| json!({"type": "url_citation", "url": url, "title": "a"});
    let item = json!({
        "type": "message",
        "content": [{"type": "output_text", "text": "Hi", "annotations": [note("a"), note("b")]}],
    });
    let part = json!({
        "type": "response.content_part.done",
        "output_index": 0,
        "content_index": 0,
        "part": item["content"][0],
    });
    let text = json!({
        "type": "response.output_text.delta", "output_index": 0, "content_index": 0, "delta": "Hi",
    });
    let read = stream(&[text, part, done(&item)]);
    let notes = read.contents().into_iter().filter_map(|it| it.annotations);
    assert_eq!(notes.flatten().count(), 2);
}

/// The client of another service.
#[derive(Debug)]
struct Other;

impl AnswerHook for Other {
    fn unknown_item(&self, item: &Value) -> Vec<Content> {
        vec![Content::text(item["type"].as_str().unwrap_or_default())]
    }

    fn update(&self, event: &RawJson, update: &mut ChatResponseUpdate) -> Result<()> {
        let event: Value = event.read()?;
        let props = update.additional_properties.get_or_insert_default();
        props.insert("saw".into(), event["type"].clone());
        Ok(())
    }

    fn answer(&self, body: &RawJson, answer: &mut ChatResponse) -> Result<()> {
        let body: Value = body.read()?;
        let props = &mut answer.additional_properties;
        props.insert("session".into(), body["agent_session_id"].clone());
        Ok(())
    }
}

#[test]
fn another_provider_can_add_what_it_does_differently() {
    let mut context = context();
    context.hook = Some(Arc::new(Other));
    let item = json!({"type": "sharepoint_call", "id": "x_1"});
    let read_whole = |context| {
        let mut body = answer(json!([item]));
        body["agent_session_id"] = json!("session_1");
        read(&body, context).unwrap()
    };
    let whole = read_whole(&context);
    assert_eq!(whole.text(), "sharepoint_call");
    assert_eq!(whole.additional_properties["session"], "session_1");

    let read = stream_with(&[added(&item), done(&item)], context);
    assert_eq!(read.updates[0].contents, []);
    assert_eq!(
        to_json(only(&read.updates[1].contents))["text"],
        "sharepoint_call"
    );
    let props = read.updates[1].additional_properties.as_ref().unwrap();
    assert_eq!(props["saw"], "response.output_item.done");
}

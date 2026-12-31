//! From the values of the framework to the JSON of the contract, and back.
//!
//! Python calls its codecs directly. They are private here, so these tests go through a run and look at what the hooks and the model
//! got.

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::sdk::{AgentContext, Interceptor, Verdict};
use agent_framework_core::types::{ChatResponse, Content, FunctionCall, JsonMap, Message, Role};
use agent_framework_core::{AgentExt, Tool};
use agent_framework_testkit::{FakeClient, answer, results, say};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

use crate::guards::{Allow, change, guard, transform};
use crate::runs::{Weather, agent, asks, asks_weather, hooks, play, weather_agent};

fn user(id: &str, text: &str) -> Message {
    let mut message = Message::user(text);
    message.message_id = Some(id.to_owned());
    message
}

#[tokio::test]
async fn test_input_codec_maps_roles_onto_the_spec_enum() {
    let guard = Allow::default();
    let agent = agent(&FakeClient::default(), hooks(guard.clone()));
    let run = agent.run([
        Message::assistant("from another agent"),
        Message::user("hi"),
    ]);
    play(run, false).await.end.unwrap();
    let event = guard.at("input").remove(0);
    assert_eq!(event["input"]["role"], "user");
    let content = &event["input"]["content"];
    assert_eq!(
        (&content[0]["role"], &content[1]["role"]),
        (&json!("external"), &json!("user"))
    );
}

/// The arguments of a tool after a change. Python has values there that JSON cannot show; here all of them are JSON.
async fn arguments_after(hook: impl Interceptor + 'static) -> Result<Value, String> {
    let got = Arc::<Mutex<Value>>::default();
    let copy = Arc::clone(&got);
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema("lookup", "", schema, move |arguments: JsonMap, _| {
        *copy.lock().unwrap() = Value::Object(arguments);
        std::future::ready("found".to_owned())
    });
    let call = asks("c1", "lookup", r#"{"location": "Seattle", "count": 1}"#);
    let agent = ChatAgent::builder(FakeClient::new([call, say("done")])).tools(tool);
    let agent = agent.middleware(hooks(hook)).build().unwrap();
    let end = play(agent.run("hi"), false).await.end;
    end.map_err(|error| error.message().to_owned())?;
    let got = got.lock().unwrap().clone();
    Ok(got)
}

#[tokio::test]
async fn test_tool_arguments_codec_merges_only_changed_keys() {
    let changed = arguments_after(change("pre_tool_call", "$target.location", "Redmond")).await;
    assert_eq!(changed, Ok(json!({"location": "Redmond", "count": 1})));
    let same = arguments_after(Allow::default()).await;
    assert_eq!(same, Ok(json!({"location": "Seattle", "count": 1})));
    let other = json!({"location": "Seattle", "extra": 1});
    let new = arguments_after(change("pre_tool_call", "$target", other.clone())).await;
    assert_eq!(new, Ok(other));
    let error = arguments_after(change("pre_tool_call", "$target", "oops")).await;
    assert!(error.unwrap_err().contains("arguments object"));
}

/// `true` and `1` are not the same value.
#[tokio::test]
async fn test_wire_equality_distinguishes_bool_from_number() {
    let changed = arguments_after(change("pre_tool_call", "$target.count", true)).await;
    assert_eq!(changed, Ok(json!({"location": "Seattle", "count": true})));
}

/// The id and the text of each message that the model got, after a hook changed the list.
async fn request_after(
    texts: &[&str],
    edit: impl Fn(&mut Vec<Value>) + Send + Sync + 'static,
) -> Vec<(Option<String>, String)> {
    let client = FakeClient::default();
    let edits = guard("pre_model_call", move |event: &AgentContext| {
        let mut messages = event["target"].as_array().unwrap().clone();
        edit(&mut messages);
        transform("$target", messages)
    });
    let agent = agent(&client, hooks(edits));
    let input: Vec<_> = texts.iter().map(|text| user(text, text)).collect();
    play(agent.run(input), false).await.end.unwrap();
    let requests = client.requests();
    let sent = requests[0].messages.visible();
    sent.map(|message| (message.message_id.clone(), message.text()))
        .collect()
}

fn same(text: &str) -> (Option<String>, String) {
    (Some(text.to_owned()), text.to_owned())
}

#[tokio::test]
async fn test_message_list_write_back_matches_by_identity_not_position() {
    let removed = request_after(&["one", "two", "three"], |list| drop(list.remove(1))).await;
    assert_eq!(removed, [same("one"), same("three")]);

    let changed = request_after(&["one", "two"], |list| list[1]["content"] = json!("TWO")).await;
    let two = (Some("two".to_owned()), "TWO".to_owned());
    assert_eq!(changed, [same("one"), two]);

    let new = json!({"role": "user", "content": "new"});
    let inserted = request_after(&["one"], move |list| list.insert(0, new.clone())).await;
    assert_eq!(inserted, [(None, "new".to_owned()), same("one")]);
}

#[tokio::test]
async fn test_model_response_codec_surfaces_hosted_tool_calls_in_content() {
    let guard = Allow::default();
    let hosted = FunctionCall {
        informational_only: true,
        ..FunctionCall::new("h1", "hosted_web_search", r#"{"q": "x"}"#)
    };
    let own = FunctionCall::new("c1", "weather_tool", r#"{"location": "Seattle"}"#);
    let first = answer(vec!["checking...".into(), hosted.into(), own.into()]);
    let client = FakeClient::new([first, say("done")]);
    let agent = weather_agent(&client, &Weather::new(), hooks(guard.clone()));
    play(agent.run("hi"), false).await.end.unwrap();
    let target = guard.at("post_model_call")[0]["target"].clone();
    let calls = target["tool_calls"].as_array().unwrap();
    assert_eq!(
        (calls.len(), &calls[0]["name"]),
        (1, &json!("weather_tool"))
    );
    let parts = target["content"][0]["content"].as_array().unwrap();
    assert!(parts.iter().any(|part| part["name"] == "hosted_web_search"));
}

/// The first answer of the model after a hook wrote its calls.
async fn calls_after(calls: Value) -> Result<ChatResponse, String> {
    let first = asks("c1", "a_tool", r#"{"x": 1}"#);
    let client = FakeClient::new([first]);
    let agent = ChatAgent::builder(client);
    let agent = agent.tool_loop(|config| config.is_enabled = false);
    let set = hooks(change("post_model_call", "$target.tool_calls", calls));
    let end = play(agent.middleware(set).build().unwrap().run("hi"), false).await;
    let answer = end.end.map_err(|error| error.message().to_owned())?;
    Ok(ChatResponse::new(answer.messages))
}

#[tokio::test]
async fn test_tool_call_name_and_args_write_back_rules() {
    let renamed = json!([{"id": "c1", "name": "b_tool", "args": {"x": 1}}]);
    let answer = calls_after(renamed).await.unwrap();
    let call = answer.messages[0].contents[0].as_function_call().unwrap();
    assert_eq!(
        (call.name.as_str(), call.call_id.as_str()),
        ("b_tool", "c1")
    );
    for broken in [
        json!([{"id": "c1", "name": "b_tool", "args": null}]),
        json!([{"id": "c1", "name": "b_tool"}]),
    ] {
        let error = calls_after(broken).await.unwrap_err();
        assert!(error.contains("args an object"), "{error}");
    }
}

#[tokio::test]
async fn test_tool_result_codec_round_trip() {
    let calls = [Verdict::allow(), transform("$target", "scrubbed")];
    for (verdict, expected) in calls.into_iter().zip(["weather in Seattle", "scrubbed"]) {
        let guard = guard("post_tool_call", move |event: &AgentContext| {
            assert_eq!(event["target"], "weather in Seattle");
            verdict.clone()
        });
        let client = FakeClient::new([asks_weather("Seattle"), say("done")]);
        let agent = weather_agent(&client, &Weather::new(), hooks(guard));
        let answer = play(agent.run("hi"), false).await.end.unwrap();
        assert_eq!(results(&answer.messages), [("call_1", expected)]);
    }
}

#[tokio::test]
async fn test_output_codec_untouched_target_is_a_no_op() {
    let mut message = Message::new(Role::ASSISTANT, vec![Content::text("hello")]);
    message.message_id = Some("m1".to_owned());
    let client = FakeClient::new([ChatResponse::new(vec![message.clone()])]);
    let agent = agent(&client, hooks(change("output", "$target.content", "hello")));
    let answer = play(agent.run("hi"), false).await.end.unwrap();
    assert_eq!(answer.messages[0].contents, message.contents);
    assert_eq!(answer.messages[0].message_id, message.message_id);
}

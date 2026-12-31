use std::collections::BTreeMap;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{AgentExt as _, ChatOptions, Instructions, ResponseFormat, ToolChoice};
use agent_framework_testkit::{FakeClient, tool};
use serde_json::json;

use crate::support::{last, play};

/// Options without an empty field. A new field does not compile here before somebody gives it a value.
fn all(name: &str, number: f64) -> ChatOptions {
    let map = |value: serde_json::Value| -> JsonMap {
        JsonMap::from_iter([(name.to_owned(), value), ("both".to_owned(), json!(number))])
    };
    ChatOptions {
        model: Some(format!("{name}-model")),
        instructions: Some(Instructions::Text(format!("{name} instructions"))),
        tools: vec![tool(name, &[], |_| "ok".to_owned())],
        tool_choice: Some(ToolChoice::function(name)),
        allow_multiple_tool_calls: Some(number > 0.5),
        response_format: Some(ResponseFormat::schema(name, json!({"type": "object"}))),
        temperature: Some(number),
        top_p: Some(number),
        max_tokens: Some(if number > 0.5 { 200 } else { 100 }),
        stop: Some(vec![format!("{name}-stop")]),
        seed: Some(if number > 0.5 { 2 } else { 1 }),
        logit_bias: BTreeMap::from([(name.to_owned(), number)]),
        frequency_penalty: Some(number),
        presence_penalty: Some(number),
        metadata: map(json!("m")),
        user: Some(format!("{name}-user")),
        store: Some(false),
        conversation_id: None,
        continuation_token: None,
        extra: map(json!("e")),
        additional_properties: map(json!("a")),
    }
}

/// The options that the client gets.
async fn merged(agent: &ChatOptions, run: ChatOptions) -> ChatOptions {
    let client = FakeClient::default();
    let agent = ChatAgent::builder(client.clone()).options(agent);
    let agent = agent.build().unwrap();
    play(agent.run("test").options(run), false).await.unwrap();
    last(&client).options
}

fn assert_same(one: &ChatOptions, other: &ChatOptions) {
    assert_eq!(format!("{one:?}"), format!("{other:?}"));
}

#[tokio::test]
async fn chat_options_merging_uses_agent_options_when_request_has_none_async() {
    let options = all("agent", 0.1);
    assert_same(&merged(&options, ChatOptions::default()).await, &options);
}

#[tokio::test]
async fn chat_options_merging_uses_request_options_when_agent_has_none_async() {
    let options = all("request", 0.9);
    let seen = merged(&ChatOptions::default(), options.clone()).await;
    assert_same(&seen, &options);
}

#[tokio::test]
async fn chat_options_merging_prioritizes_request_options_over_agent_options_async() {
    let (agent, request) = (all("agent", 0.1), all("request", 0.9));
    let seen = merged(&agent, request.clone()).await;
    let mut expected = request.clone();
    let joined = "agent instructions\nrequest instructions";
    expected.instructions = Some(Instructions::Text(joined.to_owned()));
    expected.tools = [agent.tools, request.tools].concat();
    expected.logit_bias.extend(agent.logit_bias);
    for (map, of_agent) in [
        (&mut expected.metadata, agent.metadata),
        (&mut expected.extra, agent.extra),
        (
            &mut expected.additional_properties,
            agent.additional_properties,
        ),
    ] {
        map.insert("agent".to_owned(), of_agent["agent"].clone());
    }
    // The order of the keys in a map says nothing.
    let sorted = |mut options: ChatOptions| {
        options.metadata.sort_keys();
        options.extra.sort_keys();
        options.additional_properties.sort_keys();
        options
    };
    assert_same(&sorted(seen), &sorted(expected));
}

#[tokio::test]
async fn chat_options_merging_handles_all_scalar_properties_correctly_async() {
    let request = ChatOptions {
        max_tokens: Some(200),
        temperature: Some(0.3),
        instructions: Some(Instructions::Text("request instructions".to_owned())),
        stop: Some(vec!["request-stop".to_owned()]),
        ..ChatOptions::default()
    };
    let agent = all("agent", 0.1);
    let seen = merged(&agent, request).await;
    let joined = "agent instructions\nrequest instructions";
    let expected = ChatOptions {
        max_tokens: Some(200),
        temperature: Some(0.3),
        instructions: Some(Instructions::Text(joined.to_owned())),
        stop: Some(vec!["request-stop".to_owned()]),
        ..agent
    };
    assert_same(&seen, &expected);
}

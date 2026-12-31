//! `pre_tool_call` and `post_tool_call`: the arguments and the result of a tool.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::AgentHooks;
use agent_framework_agent_hooks::sdk::Interceptor;
use agent_framework_core::types::{Content, FunctionResult, JsonMap};
use agent_framework_core::{AgentExt, Tool};
use agent_framework_testkit::{FakeClient, results, say};
use serde_json::{Value, json};

use crate::guards::{Allow, change};
use crate::runs::{asks, play};

/// What one tool call did.
struct Called {
    /// The arguments that the tool got.
    arguments: Value,
    /// The text that the model read.
    result: String,
    /// The result as the hooks saw it.
    shown: Value,
}

async fn call(arguments: &str, result: Vec<Content>, guard: impl Interceptor + 'static) -> Called {
    let got = Arc::<Mutex<Value>>::default();
    let copy = Arc::clone(&got);
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema("lookup", "", schema, move |arguments: JsonMap, _| {
        *copy.lock().unwrap() = Value::Object(arguments);
        std::future::ready(result.clone())
    });
    let looks = Allow::default();
    let set = AgentHooks::new().interceptor(looks.clone());
    let set = set.interceptor(guard).middleware().unwrap();
    let client = FakeClient::new([asks("c1", "lookup", arguments), say("done")]);
    let agent = ChatAgent::builder(client).tools(tool);
    let agent = agent.middleware(set).build().unwrap();
    let answer = play(agent.run("hi"), false).await.end.unwrap();
    let arguments = got.lock().unwrap().clone();
    Called {
        arguments,
        result: results(&answer.messages)[0].1.to_owned(),
        shown: looks.at("post_tool_call")[0]["target"].clone(),
    }
}

/// An argument with a null is there, and only the changed one is new.
#[tokio::test]
async fn tool_arguments_codec_isolates_changes_to_structured_arguments() {
    let arguments = r#"{"filter": {"category": "books"}, "limit": null}"#;
    let guard = change("pre_tool_call", "$target.filter.category", "music");
    let called = call(arguments, vec!["found".into()], guard).await;
    let expected = json!({"filter": {"category": "music"}, "limit": null});
    assert_eq!(called.arguments, expected);
}

/// A result of the model always has a text, so nothing is an empty one.
#[tokio::test]
async fn tool_result_codec_accepts_explicit_null_replacement() {
    let guard = change("post_tool_call", "$target", json!(null));
    let called = call("{}", vec!["Draft".into()], guard).await;
    assert_eq!(called.result, "");
}

#[tokio::test]
async fn tool_result_codec_projects_multiple_contents_in_order() {
    let mut inner = FunctionResult::new("call-1", Vec::new());
    inner.result = Some(json!({"count": 2}));
    let result = vec!["first".into(), inner.into(), "last".into()];
    let called = call("{}", result, Allow::default()).await;
    assert_eq!(called.shown, json!(["first", {"count": 2}, "last"]));
}

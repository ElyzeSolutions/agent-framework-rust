//! `ClientHeadersExtensionsTests.cs`: extra headers of one run.

use std::sync::Arc;

use agent_framework_agent::AgentTool;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{AgentExt as _, ChatOptions, Tool};
use agent_framework_foundry::FoundryAgent;
use serde_json::{Value, json};
use tokio::sync::Barrier;

use crate::agents::{Script, answered, calls_function, function};
use crate::requests::{map, open, run};

const NAME: &str = "x-client-end-user-id";

/// The options of a run for this user.
fn of_user(user: &str) -> ChatOptions {
    open(json!({"extra_headers": {NAME: user}}))
}

fn text(text: &str) -> Value {
    answered(text, json!({}))
}

/// The user in the header of each request.
fn users(service: &Script) -> Vec<Option<String>> {
    let requests = service.requests();
    let users = requests.iter().map(|it| it.headers.get(NAME));
    users
        .map(|it| it.map(|it| it.to_str().unwrap().to_owned()))
        .collect()
}

#[test]
fn end_to_end_use_client_headers_stamps_on_wire_async() {
    let service = Script::new([text("a")]);
    run(async { service.agent().run("hi").options(of_user("alice")).await }).unwrap();
    assert_eq!(users(&service), [Some("alice".to_owned())]);
    // It is a header and no part of the body.
    let body = service.bodies()[0].to_string();
    assert!(!body.contains("alice"), "{body}");
}

#[test]
fn end_to_end_use_client_headers_streaming_stamps_on_wire_async() {
    let service = Script::new([text("a")]);
    let agent = service.agent();
    let stream = agent.run("hi").options(of_user("carol")).stream();
    run(async { stream.finish().await }).unwrap();
    assert_eq!(users(&service), [Some("carol".to_owned())]);
}

#[test]
fn client_headers_agent_streaming_applies_scope_for_every_update_async() {
    let service = Script::new([calls_function(json!({})), text("a")]);
    let agent = service.agent();
    let run_ = agent.run("hi").options(of_user("carol")).tool(function());
    run(async { run_.stream().finish().await }).unwrap();
    assert_eq!(
        users(&service),
        [Some("carol".to_owned()), Some("carol".to_owned())]
    );
}

#[test]
fn end_to_end_non_streaming_second_run_does_not_inherit_header_on_wire_async() {
    let service = Script::new([text("a"), text("b")]);
    let agent = service.agent();
    run(async {
        agent.run("hi").options(of_user("alice")).await.unwrap();
        agent.run("hi").await.unwrap();
    });
    assert_eq!(users(&service), [Some("alice".to_owned()), None]);
}

/// The outer agent asks the inner one with the tool `my_func`, and then goes on.
fn nested(is_streamed: bool) {
    let inner = Script::new([text("inner")]);
    let outer = Script::new([calls_function(json!({})), text("outer")]);
    let tool = AgentTool::new(inner.agent()).name("my_func");
    // The recorded call has no arguments, so the tool must take none.
    let tool = tool.build().unwrap();
    let ask = Tool::with_schema("my_func", "", json!({"type": "object"}), {
        move |_: JsonMap, context| {
            let tool = tool.clone();
            async move { tool.invoke(map(json!({"task": "go"})), context).await }
        }
    });
    let agent = outer.agent();
    let run_ = agent.run("hi").options(of_user("alice")).tool(ask);
    run(async {
        if is_streamed {
            run_.stream().finish().await
        } else {
            run_.await
        }
    })
    .unwrap();
    assert_eq!(users(&inner), [None]);
    assert_eq!(
        users(&outer),
        [Some("alice".to_owned()), Some("alice".to_owned())]
    );
}

#[test]
fn client_headers_agent_nested_headerless_run_does_not_inherit_scope_async() {
    nested(false);
}

#[test]
fn client_headers_agent_streaming_headerless_nested_run_does_not_inherit_scope_async() {
    nested(true);
}

/// The first text that the user wrote in this body.
fn question(body: &Value) -> Option<String> {
    let text = &body["input"][0]["content"][0]["text"];
    text.as_str().map(str::to_owned)
}

#[test]
fn client_headers_scope_is_async_local_isolated_and_auto_restores_async() {
    let first = || calls_function(json!({"id": "r"}));
    let service = Script::new([first(), first(), text("a"), text("b")]);
    // No run goes on before both are in their tool.
    let both = Arc::new(Barrier::new(2));
    let wait = Tool::with_schema("my_func", "", json!({"type": "object"}), {
        move |_: JsonMap, _| {
            let both = Arc::clone(&both);
            async move {
                both.wait().await;
                "ok".to_owned()
            }
        }
    });
    let agent = service.agent();
    let ask = |agent: &FoundryAgent, name: &str| {
        let options = ChatOptions {
            store: Some(false),
            ..of_user(name)
        };
        let run = agent.run(name).options(options).tool(wait.clone());
        run.stream()
    };
    let (alice, bob) = (ask(&agent, "alice"), ask(&agent, "bob"));
    let (alice, bob) = run(async { tokio::join!(alice.finish(), bob.finish()) });
    alice.unwrap();
    bob.unwrap();
    let asked: Vec<_> = service.bodies().iter().map(question).collect();
    assert_eq!(asked.len(), 4);
    assert_eq!(asked, users(&service));
}

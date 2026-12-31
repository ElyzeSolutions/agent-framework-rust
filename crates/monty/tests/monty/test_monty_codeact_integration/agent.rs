//! The tool inside of an agent.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::AgentExt as _;
use agent_framework_core::types::{ContentKind, FunctionCall};
use agent_framework_monty::{MontyCodeActProvider, MontyRuntime};
use agent_framework_testkit::{FakeClient, Reply, answer, in_time, results, say};
use serde_json::{Value, json};

use super::add;
use crate::common::{execute, guest, idle, provider, texts, with_tools};
use crate::helpers::turn_of;

/// `print(await add(a=…, b=…))`
fn adding(a: i64, b: i64) -> Arc<dyn MontyRuntime> {
    guest(move |mut guest| async move {
        let sum = guest.call("add", json!({"a": a, "b": b})).await?;
        guest.print(sum);
        Ok(Value::Null)
    })
}

#[tokio::test]
async fn test_provider_run_tool_executes_real_monty_end_to_end() {
    let turn = turn_of(&provider(adding(10, 32), with_tools(vec![add()]))).await;
    assert_eq!(texts(&execute(&turn.tools[0], "code").await), ["42\n"]);
}

/// The model runs code once and then says the result.
fn model() -> FakeClient {
    let code = r#"{"code": "print(await add(a=6, b=7))"}"#;
    let call = FunctionCall::new("execute_code_call", "execute_code", code);
    let say_result = Reply::decide(|request| {
        let results = results(request.messages.visible());
        assert_eq!(results.len(), 1);
        say(format!("answer: {}", results[0].1.trim()))
    });
    FakeClient::new([answer(vec![call.into()])]).then(say_result)
}

fn agent(client: &FakeClient, provider: MontyCodeActProvider) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).provider(provider);
    agent.build().unwrap()
}

#[tokio::test]
async fn test_approval_required_tool_gates_execute_code_end_to_end() {
    let restricted = || with_tools(vec![add().needs_approval()]);
    let turn = turn_of(&idle(restricted())).await;
    let state: Value = turn.session.get("monty_codeact").unwrap().unwrap();
    assert_eq!(state["approval_mode"], "always_require");
    // The run ends with the question. The interpreter did not start.
    let client = model();
    let agent = agent(&client, idle(restricted()));
    let response = in_time(agent.run("add")).await.unwrap();
    let mut contents = response
        .messages
        .iter()
        .flat_map(|message| &message.contents);
    let is_question = contents.any(|part| matches!(part.kind, ContentKind::ApprovalRequest(_)));
    assert!(is_question);
    assert_eq!(client.calls(), 1);
}

#[tokio::test]
async fn test_agent_runs_monty_codeact_end_to_end() {
    let client = model();
    let agent = agent(&client, provider(adding(6, 7), with_tools(vec![add()])));
    let response = in_time(agent.run("Use CodeAct")).await.unwrap();
    assert_eq!(response.text(), "answer: 13");
    assert_eq!(client.calls(), 2);
}

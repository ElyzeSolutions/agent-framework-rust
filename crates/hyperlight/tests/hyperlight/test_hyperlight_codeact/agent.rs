//! The provider in a run.

use agent_framework_agent::ChatAgent;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::FunctionCall;
use agent_framework_core::{AgentExt as _, Instructions, Tool};
use agent_framework_testkit::{FakeClient, Recorder, Reply, answer, in_time, results, say};
use serde_json::{Value, json};

use super::tool::dangerous_compute;
use crate::common::{compute, execute, provider, texts, turn_of, with_tools};
use crate::helpers::{idle, usual};

#[tokio::test]
async fn test_provider_injects_run_scoped_execute_code_tool() {
    let provider = idle(with_tools(vec![compute()]));
    let process = FreshProcess::start();
    assert_eq!(process.token(), None);
    let turn = turn_of(&provider).await;
    // Hyperlight has the number 81 in the list of Python.
    assert_eq!(process.token().as_deref(), Some("v1.200000000000000000000"));
    let state: Value = turn.session.get("hyperlight_codeact").unwrap().unwrap();
    assert_eq!(state["tool_names"], json!(["compute"]));
    assert_eq!(state["approval_mode"], "never_require");
    let [Instructions::Text(instructions)] = &turn.instructions[..] else {
        panic!("{:?}", turn.instructions);
    };
    assert!(!instructions.contains("compute"));
    assert!(!instructions.contains("Filesystem capabilities:"));
    let [tool] = &turn.tools[..] else {
        panic!("{:?}", turn.tools);
    };
    assert_eq!(tool.name(), "execute_code");
    assert!(!tool.spec().needs_approval);
    // The run keeps its tools.
    provider.remove_tool("compute");
    assert!(tool.spec().description.contains("- `compute`:"));
    assert_eq!(texts(&execute(tool, "compute").await), ["42\n"]);
}

#[tokio::test]
async fn test_agent_runs_hyperlight_codeact_end_to_end_with_fake_sandbox() {
    let call = FunctionCall::new(
        "execute_code_call",
        "execute_code",
        r#"{"code": "compute"}"#,
    );
    let last = Reply::decide(|request| {
        assert_eq!(
            results(request.messages.visible()),
            [("execute_code_call", "42\n")]
        );
        say("The sandbox returned 42.")
    });
    let client = FakeClient::new([answer(vec![call.into()])]).then(last);
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let provider = provider(&sandboxes, with_tools(vec![compute()]));
    let agent = ChatAgent::builder(client.clone()).provider(provider);
    // The own tool of the agent is not for the code.
    let agent = agent.tools(dangerous_compute()).build().unwrap();
    let response = in_time(agent.run("Use the sandbox to add 20 and 22.")).await;
    assert_eq!(response.unwrap().text(), "The sandbox returned 42.");
    assert_eq!(client.calls(), 2);
    let setups = fake.setups();
    assert_eq!(setups.len(), 1);
    assert_eq!(setups[0].tools, ["compute"]);
}

#[tokio::test]
async fn test_execute_code_tool_parent_span_for_host_tools() {
    let recording = Recorder::start();
    let tool: Tool = idle(with_tools(vec![compute()])).tool();
    execute(&tool, "compute").await;
    let outer = recording.span("execute_tool execute_code");
    let inner = recording.span("execute_tool compute");
    assert!(inner.is_in(&outer));
}

//! Calls of tools and their results.

use agent_framework_core::types::{Content, Message};
use serde_json::{Value, json};

use crate::support::cites::assistant;
use crate::support::{Caller, Reply, agent, call, content, host, messages, types};

pub(in crate::test_responses) const SECRET: &str = "test-token-value at /srv/private/tool.py";

async fn say(all: Vec<Message>) -> Reply {
    Caller::local(host(&agent(messages(all))))
        .say("Hello", false)
        .await
}

fn mcp_call(id: &str, arguments: &str) -> Content {
    content(json!({
        "type": "mcp_server_tool_call", "call_id": id, "tool_name": "search",
        "server_name": "api_specs", "arguments": arguments,
    }))
}

fn mcp_result(id: &str, output: &Value) -> Content {
    content(json!({"type": "mcp_server_tool_result", "call_id": id, "output": output}))
}

/// The result of a tool whose error has a secret.
pub(in crate::test_responses) fn failed_call() -> Vec<Message> {
    let result = json!({
        "type": "function_result", "call_id": "call_1", "result": "Error: Function failed.",
        "exception": SECRET,
    });
    vec![
        assistant(vec![call("call_1", "get_weather", json!({}))]),
        Message::tool(vec![content(result)]),
    ]
}

#[tokio::test]
async fn test_function_result_omits_internal_exception() {
    let reply = say(failed_call()).await;
    let result = &reply.output_of("function_call_output")[0];
    assert_eq!(result["output"], "Error: Function failed.");
    assert!(!reply.body.contains(SECRET));
}

#[tokio::test]
async fn test_function_result_serializes_json_safely() {
    let cases = [
        (json!(0), "0"),
        (json!(false), "false"),
        (
            json!({"count": 0, "ok": false}),
            "{\"count\": 0, \"ok\": false}",
        ),
    ];
    for (result, expected) in cases {
        let result = json!({"type": "function_result", "call_id": "call_1", "result": result});
        let reply = say(vec![
            assistant(vec![call("call_1", "get_value", json!({}))]),
            Message::tool(vec![content(result)]),
        ])
        .await;
        let item = &reply.output_of("function_call_output")[0];
        assert_eq!(item["output"], expected);
    }
}

#[tokio::test]
async fn test_shell_call_preserves_execution_limits() {
    let action = json!({
        "commands": ["python --version"], "timeout_ms": 30_000, "max_output_length": 4096,
    });
    let mut shell = action.clone();
    shell["type"] = json!("shell_tool_call");
    shell["call_id"] = json!("shell_1");
    shell["status"] = json!("completed");
    let reply = say(vec![assistant(vec![content(shell)])]).await;
    assert_eq!(reply.output_of("shell_call")[0]["action"], action);
}

#[tokio::test]
async fn test_shell_result_preserves_outcomes() {
    let output = |stdout: &str, stderr: &str, code: Option<i32>| {
        json!({
            "type": "shell_command_output", "stdout": stdout, "stderr": stderr, "exit_code": code,
            "timed_out": code.is_none(),
        })
    };
    let result = json!({"type": "shell_tool_result", "call_id": "shell_1", "outputs": [
        output("ok", "", Some(0)),
        output("", "command failed", Some(3)),
        output("partial", "timeout details", None),
    ]});
    let reply = say(vec![Message::tool(vec![content(result)])]).await;
    let exit = |code: i32| json!({"type": "exit", "exit_code": code});
    let expected = json!([
        {"stdout": "ok", "stderr": "", "outcome": exit(0)},
        {"stdout": "", "stderr": "command failed", "outcome": exit(3)},
        {"stdout": "partial", "stderr": "timeout details", "outcome": {"type": "timeout"}},
    ]);
    assert_eq!(reply.output_of("shell_call_output")[0]["output"], expected);
}

#[tokio::test]
async fn test_hosted_mcp_call_and_result_persist_as_single_mcp_call() {
    let found = json!([{"type": "text", "text": "found 10 cats"}]);
    let reply = say(vec![
        assistant(vec![mcp_call("mcp_abc123", "{\"q\": \"cats\"}")]),
        Message::tool(vec![mcp_result("mcp_abc123", &found)]),
        Message::assistant("I found 10 cats!"),
    ])
    .await;
    let output = reply.output();
    assert_eq!(types(&output), ["mcp_call", "message"]);
    assert_eq!(output[0]["id"], "mcp_abc123");
    assert_eq!(output[0]["output"], "found 10 cats");
}

#[tokio::test]
async fn test_mcp_result_serialization_matches_with_and_without_correlated_call() {
    let outputs = [
        json!({"count": 0, "ok": false}),
        json!({"text": "ok", "count": 0}),
    ];
    for output in outputs {
        let with_call = say(vec![
            assistant(vec![mcp_call("mcp_correlated", "{}")]),
            Message::tool(vec![mcp_result("mcp_correlated", &output)]),
        ])
        .await;
        let alone = say(vec![Message::tool(vec![mcp_result(
            "mcp_uncorrelated",
            &output,
        )])])
        .await;
        let with_call = with_call.output_of("mcp_call")[0]["output"].clone();
        let alone = alone.output_of("custom_tool_call_output")[0]["output"].clone();
        assert_eq!(with_call, alone);
        let text: Value = serde_json::from_str(with_call.as_str().unwrap()).unwrap();
        assert_eq!(text, output);
    }
}

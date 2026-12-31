//! Python in a real virtual machine.

use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, FunctionCall, JsonMap};
use agent_framework_core::{AgentExt as _, Tool, ToolError};
use agent_framework_hyperlight::{AllowedDomain, HyperlightOptions, SandboxLimits};
use agent_framework_testkit::{FakeClient, Reply, answer, in_time, results, say};
use serde_json::json;

use crate::common::real::{Server, sandboxes};
use crate::common::{
    compute, details, errors, execute, numbers, provider, texts, turn_of, with_tools,
};
use crate::helpers::{files, with_folder};

fn detailed(options: HyperlightOptions) -> HyperlightOptions {
    HyperlightOptions {
        detailed_errors: true,
        ..options
    }
}

/// Runs code in a new virtual machine.
async fn run(options: HyperlightOptions, code: &str) -> Vec<Content> {
    execute(&provider(&sandboxes(), detailed(options)).tool(), code).await
}

#[tokio::test]
async fn test_agent_runs_hyperlight_codeact_end_to_end_with_real_sandbox() {
    let code = "total = call_tool(\"compute\", a=20, b=22)\nprint(total)";
    let call = FunctionCall::new(
        "execute_code_call",
        "execute_code",
        json!({"code": code}).to_string(),
    );
    let last = Reply::decide(|request| {
        assert_eq!(
            results(request.messages.visible()),
            [("execute_code_call", "42\n")]
        );
        say("The sandbox returned 42.")
    });
    let client = FakeClient::new([answer(vec![call.into()])]).then(last);
    let provider = provider(&sandboxes(), with_tools(vec![compute()]));
    let agent = ChatAgent::builder(client.clone()).provider(provider);
    let agent = agent.build().unwrap();
    let response = in_time(agent.run("Use the sandbox to add 20 and 22.")).await;
    assert_eq!(response.unwrap().text(), "The sandbox returned 42.");
    assert_eq!(client.calls(), 2);
}

#[tokio::test]
async fn test_provider_run_tool_writes_files_with_real_sandbox() {
    let folder = tempfile::tempdir().unwrap();
    let options = with_folder(folder.path(), SandboxLimits::default());
    let provider = provider(&sandboxes(), detailed(options));
    let turn = turn_of(&provider).await;
    let code = "
with open('/output/result.txt', 'w', encoding='utf-8') as f:
    f.write('hello from sandbox')
print('validated')
";
    let contents = execute(&turn.tools[0], code).await;
    assert!(errors(&contents).is_empty(), "{contents:?}");
    assert_eq!(texts(&contents), ["validated\n"]);
    let wanted = b"hello from sandbox".to_vec();
    assert_eq!(files(&contents), [("/output/result.txt", wanted)]);
}

#[tokio::test]
async fn test_execute_code_tool_rejects_sparse_file_with_real_sandbox() {
    let folder = tempfile::tempdir().unwrap();
    let options = with_folder(folder.path(), SandboxLimits::default());
    let code = "
with open('/output/sparse.bin', 'wb') as output:
    output.seek((2 << 30) - 1)
    output.write(b'X')
print('guest-finished')
";
    let contents = run(options, code).await;
    assert!(files(&contents).iter().all(|(_, bytes)| bytes.is_empty()));
    assert!(details(&contents).is_some(), "{contents:?}");
}

/// Python goes to a server in the internet with a socket. This guest has no sockets, only HTTP, and no test here leaves the computer.
#[tokio::test]
async fn test_provider_run_tool_pings_bing_with_real_sandbox() {
    let server = Server::start(Duration::ZERO);
    let provider = provider(&sandboxes(), detailed(HyperlightOptions::default()));
    let domain = AllowedDomain::new(&server.address.to_string()).unwrap();
    provider.add_allowed_domains([domain]);
    let turn = turn_of(&provider).await;
    let code = format!(
        "answer = http_get('http://{}/ping')\nprint(answer['status'], answer['body'])",
        server.address
    );
    let contents = execute(&turn.tools[0], &code).await;
    assert_eq!(texts(&contents), ["200 pong\n"], "{contents:?}");
    assert_eq!(server.lines(), ["GET /ping HTTP/1.1"]);
}

#[tokio::test]
async fn test_sandbox_runs_simple_code() {
    let contents = run(HyperlightOptions::default(), "print(\"hello\")").await;
    assert_eq!(texts(&contents), ["hello\n"]);
}

#[tokio::test]
async fn test_sandbox_stdout_and_stderr_captured() {
    let code = "import sys\nprint(\"out\")\nprint(\"err\", file=sys.stderr)";
    let contents = run(HyperlightOptions::default(), code).await;
    assert!(errors(&contents).is_empty(), "{contents:?}");
    let texts = texts(&contents).concat();
    assert!(texts.contains("out") && texts.contains("err"), "{texts}");
}

#[tokio::test]
async fn test_sandbox_code_failure_returns_nonzero_exit() {
    let contents = run(HyperlightOptions::default(), "raise ValueError('boom')").await;
    assert!(details(&contents).unwrap().contains("boom"));
}

#[tokio::test]
async fn test_sandbox_snapshot_restore_keeps_sandbox_functional() {
    let sandboxes = sandboxes();
    let tool = provider(&sandboxes, HyperlightOptions::default()).tool();
    // Each run starts from the saved state.
    for word in ["before snapshot", "after restore", "after another one"] {
        let contents = execute(&tool, &format!("print('{word}')")).await;
        assert_eq!(texts(&contents), [format!("{word}\n")]);
    }
    assert_eq!(sandboxes.ready(), 1);
}

#[tokio::test]
async fn test_sandbox_with_tool_registration_and_execution() {
    let options = with_tools(vec![numbers("multiply", |a, b| a * b)]);
    let contents = run(
        options,
        "result = call_tool(\"multiply\", a=6, b=7)\nprint(result)",
    )
    .await;
    assert_eq!(texts(&contents), ["42\n"]);
}

#[tokio::test]
async fn test_sandbox_async_callback_round_trips_with_real_sandbox() {
    let schema = json!({
        "type": "object",
        "properties": {"a": {"type": "integer"}, "b": {"type": "integer"}},
    });
    let slow = Tool::with_schema("compute", "", schema, |values: JsonMap, _| async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        agent_framework_core::Json(values["a"].as_i64().unwrap() + values["b"].as_i64().unwrap())
    });
    let code = "total = call_tool(\"compute\", a=20, b=22)\nprint(total)";
    let contents = run(with_tools(vec![slow]), code).await;
    assert_eq!(texts(&contents), ["42\n"]);
}

#[tokio::test]
async fn test_host_error_policy_with_real_sandbox() {
    const SECRET: &str = "the password is 1234";
    let schema = json!({"type": "object", "properties": {}});
    for detailed_errors in [false, true] {
        let failing = Tool::with_schema(
            "failing_host_tool",
            "",
            schema.clone(),
            |_: JsonMap, _| async { Err::<String, _>(ToolError::message(SECRET)) },
        );
        let options = HyperlightOptions {
            detailed_errors,
            ..with_tools(vec![failing])
        };
        let tool = provider(&sandboxes(), options).tool();
        let code = "
try:
    call_tool('failing_host_tool')
except Exception as error:
    print(str(error))
";
        let contents = execute(&tool, code).await;
        let text = texts(&contents).concat();
        assert_eq!(text.contains(SECRET), detailed_errors, "{contents:?}");
        if !detailed_errors {
            assert!(text.contains("Host tool execution failed."), "{text}");
        }
    }
}

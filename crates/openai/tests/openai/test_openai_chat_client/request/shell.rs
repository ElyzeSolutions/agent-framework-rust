//! The shell tool, and commands in the conversation.

use agent_framework_core::types::{Content, ErrorKind, Message, Raw, ShellOutput};
use agent_framework_core::{ChatOptions, ResponseFormat, Tool, ToolContext};
use agent_framework_openai::request::{hosted_shell, local_shell};
use serde_json::{Value, json};

use crate::requests::{assistant, body_of, continued, map, one_tool, stateless, with_tools, write};

fn run_shell() -> Tool {
    let schema = json!({"type": "object", "properties": {"command": {"type": "string"}}});
    Tool::with_schema(
        "run_shell",
        "",
        schema,
        async |it: Value, _: ToolContext| it["command"].to_string(),
    )
}

#[test]
fn test_get_shell_tool_basic() {
    let tool = one_tool(hosted_shell(None).unwrap());
    assert_eq!(
        tool,
        json!({"type": "shell", "environment": {"type": "container_auto"}})
    );
}

#[test]
fn test_get_shell_tool_rejects_local_without_func() {
    let error = hosted_shell(Some(map(json!({"type": "local"})))).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("Local shell requires func"));
}

#[test]
fn test_get_shell_tool_local_executor_maps_to_shell_tool() {
    let sent = one_tool(local_shell(run_shell()).unwrap());
    assert_eq!(
        sent,
        json!({"type": "shell", "environment": {"type": "local"}})
    );
}

#[test]
fn test_prepared_local_shell_tool_survives_structured_output_request() {
    let schema = json!({"type": "object", "properties": {"location": {"type": "string"}}});
    let sent = body_of(ChatOptions {
        response_format: Some(ResponseFormat::schema("OutputStruct", schema)),
        ..with_tools(vec![local_shell(run_shell()).unwrap()])
    });
    assert_eq!(
        sent["tools"],
        json!([{"type": "shell", "environment": {"type": "local"}}])
    );
    assert_eq!(sent["text"]["format"]["name"], "OutputStruct");
}

/// In Rust a changed tool is another tool. It has the same code and the same counters.
#[test]
fn test_get_shell_tool_reuses_function_tool_instance() {
    let tool = run_shell().change(|spec| spec.description = "Run local shell command".into());
    let shell = local_shell(tool.needs_approval()).unwrap();
    assert_eq!(shell.name(), "run_shell");
    let spec = shell.spec();
    assert_eq!(spec.kind.as_deref(), Some("shell"));
    assert_eq!(spec.description, "Run local shell command");
    assert!(spec.needs_approval);
    let place = &spec.additional_properties["openai"]["shell_environment"];
    assert_eq!(*place, json!({"type": "local"}));
}

#[test]
fn test_stateless_shell_transcript_without_provider_item_fails() {
    let call = || Content::shell_call("shell-call-1", ["pwd"]);
    let result = || {
        let output = ShellOutput {
            stdout: Some("/workspace".into()),
            stderr: Some(String::new()),
            exit_code: Some(0),
            ..ShellOutput::default()
        };
        Content::shell_result("shell-call-1", vec![output.into()])
    };
    let with = |mut content: Content, raw: Value| {
        content.raw = Raw::new(raw);
        content
    };
    let other = json!({
        "id": "hosted-shell-item-1",
        "type": "shell_call",
        "call_id": "different-shell-call",
        "action": {"commands": ["pwd"]},
        "environment": {"type": "container_reference", "container_id": "container-1"},
        "status": "completed",
    });
    let item = |kind: &str| json!({"type": kind, "call_id": "shell-call-1"});
    for (content, kind) in [
        (call(), "shell_call"),
        (result(), "shell_call_output"),
        (with(call(), item("shell_call")), "shell_call"),
        (
            with(result(), item("shell_call_output")),
            "shell_call_output",
        ),
        (with(call(), other), "shell_call"),
    ] {
        let error = write(&[assistant(vec![content])], ChatOptions::default()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        let text = error.message();
        assert!(
            text.contains(&format!("cannot reconstruct {kind} ")),
            "{text}"
        );
        assert!(text.contains("shell-call-1"), "{text}");
    }
}

#[test]
fn test_prepare_messages_uses_structured_local_shell_result() {
    let output = Content::text("stderr: command failed\nexit_code: 3")
        .with_property("stdout", "")
        .with_property("stderr", "command failed")
        .with_property("exit_code", 3)
        .with_property("timed_out", false);
    let result = Content::function_result("shell-call-1", output)
        .with_property("openai.responses.shell.output_type", "shell_call_output");
    let outcome = json!({"type": "exit", "exit_code": 3});
    assert_eq!(
        stateless(&[Message::tool(vec![result])]),
        [json!({
            "call_id": "shell-call-1",
            "type": "shell_call_output",
            "output": [{"stdout": "", "stderr": "command failed", "outcome": outcome}],
        })]
    );
}

#[test]
fn test_prepare_messages_keeps_local_shell_output_under_storage() {
    let shell = Content::function_result("shell_1", "ok")
        .with_property(
            "openai.responses.shell.output_type",
            "local_shell_call_output",
        )
        .with_property(
            "openai.responses.local_shell.call_item_id",
            "lsh_server_issued",
        );
    let plain = Content::function_result("plain_1", "plain");
    let messages = [Message::tool(vec![shell, plain])];
    for mut items in [continued(&messages), stateless(&messages)] {
        assert_eq!(items.len(), 2);
        let output = items[0]["output"].take();
        let output: Value = serde_json::from_str(output.as_str().unwrap()).unwrap();
        assert_eq!(output, json!({"stdout": "ok", "exit_code": 0}));
        assert_eq!(items[0]["id"], "lsh_server_issued");
        assert_eq!(items[0]["type"], "local_shell_call_output");
        assert_eq!(items[1]["type"], "function_call_output");
    }
}

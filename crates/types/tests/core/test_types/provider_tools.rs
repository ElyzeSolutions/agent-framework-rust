//! Tools of the provider: images, MCP servers, commands and the use of a computer.

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, Arguments, ComputerCall, ComputerResult, Content,
    ContentKind, ErrorKind, McpCall, Message, Role, SafetyCheck, ShellCall, ShellOutput,
    ShellResult, ToolOutput,
};
use serde_json::{Value, json};

use super::{object, read, reread};

#[test]
fn test_image_generation_tool_contents() {
    let call = Content::image_generation_call("img-1");
    let image = Content::data(b"1234", "image/png");
    let result = Content::image_generation_result("img-1", vec![image]);

    assert_eq!(call.type_name(), "image_generation_tool_call");
    let ContentKind::ImageGenerationCall(call) = &call.kind else {
        panic!("{call:?}")
    };
    assert_eq!(call.image_id.as_deref(), Some("img-1"));
    assert_eq!(result.type_name(), "image_generation_tool_result");
    let ContentKind::ImageGenerationResult(result) = &result.kind else {
        panic!("{result:?}")
    };
    assert_eq!(result.image_id.as_deref(), Some("img-1"));
    let Some(ToolOutput::List(outputs)) = &result.outputs else {
        panic!("{result:?}")
    };
    let [ToolOutput::Content(output)] = outputs.as_slice() else {
        panic!("{outputs:?}")
    };
    assert_eq!(output.type_name(), "data");
}

fn mcp_call(content: &Content) -> &McpCall {
    let ContentKind::McpCall(call) = &content.kind else {
        panic!("{content:?}")
    };
    call
}

#[test]
fn test_mcp_server_tool_call_and_result() {
    let arguments = object(json!({"x": 1}));
    let call = Content::mcp_call("c-1", "server", "tool", arguments.clone());
    assert_eq!(call.type_name(), "mcp_server_tool_call");
    assert_eq!(call.arguments(), Some(&Arguments::Map(arguments)));
    assert!(call.is_informational());

    let result = Content::mcp_result("c-1", json!([{"type": "text", "text": "done"}]));
    assert_eq!(result.type_name(), "mcp_server_tool_result");
    let output = &result.to_json()["output"];
    assert_eq!(*output, json!([{"type": "text", "text": "done"}]));

    let without_id = Content::mcp_call("", "server", "tool", "");
    assert_eq!(mcp_call(&without_id).call_id, "");
}

#[test]
fn test_mcp_server_tool_call_is_always_informational_only() {
    let direct = Content::from(McpCall {
        call_id: "c-1".into(),
        tool_name: "tool".into(),
        ..McpCall::default()
    });
    assert!(direct.is_informational());

    let mut data = direct.to_json();
    assert!(!data.contains_key("informational_only"));

    data.insert("informational_only".into(), Value::from(false));
    let restored = Content::from_json(data).unwrap();
    assert!(restored.is_informational());
    assert_eq!(restored, direct);
}

fn shell_call(content: &Content) -> &ShellCall {
    let ContentKind::ShellCall(call) = &content.kind else {
        panic!("{content:?}")
    };
    call
}

fn shell_result(content: &Content) -> &ShellResult {
    let ContentKind::ShellResult(result) = &content.kind else {
        panic!("{content:?}")
    };
    result
}

fn shell_outputs(content: &Content) -> Vec<&ShellOutput> {
    let outputs = shell_result(content).outputs.iter().flatten();
    outputs
        .map(|output| {
            let ContentKind::ShellOutput(output) = &output.kind else {
                panic!("{output:?}")
            };
            output
        })
        .collect()
}

#[test]
fn test_shell_tool_call_content_creation() {
    let content = Content::from(ShellCall {
        call_id: Some("shell-1".into()),
        commands: Some(vec!["ls -la".into(), "pwd".into()]),
        timeout_ms: Some(60000),
        max_output_length: Some(4096),
        status: Some("completed".into()),
    });
    assert_eq!(content.type_name(), "shell_tool_call");
    let call = shell_call(&content);
    assert_eq!(call.call_id.as_deref(), Some("shell-1"));
    assert_eq!(call.commands.as_deref().unwrap(), ["ls -la", "pwd"]);
    assert_eq!(call.timeout_ms, Some(60000));
    assert_eq!(call.max_output_length, Some(4096));
    assert_eq!(call.status.as_deref(), Some("completed"));
}

#[test]
fn test_shell_tool_call_content_minimal() {
    let content = Content::from(ShellCall {
        call_id: Some("shell-2".into()),
        ..ShellCall::default()
    });
    assert_eq!(content.type_name(), "shell_tool_call");
    let call = shell_call(&content);
    assert_eq!(call.call_id.as_deref(), Some("shell-2"));
    assert_eq!(call.commands, None);
    assert_eq!(call.timeout_ms, None);
    assert_eq!(call.max_output_length, None);
    assert_eq!(call.status, None);
    let expected =
        json!({"type": "shell_tool_call", "call_id": "shell-2", "additional_properties": {}});
    assert_eq!(Value::Object(content.to_json()), expected);
}

#[test]
fn test_shell_tool_result_content_creation() {
    let first = ShellOutput {
        stdout: Some("hello world\n".into()),
        exit_code: Some(0),
        timed_out: Some(false),
        ..ShellOutput::default()
    };
    let second = ShellOutput {
        stderr: Some("error msg".into()),
        exit_code: Some(1),
        timed_out: Some(false),
        ..ShellOutput::default()
    };
    let content = Content::from(ShellResult {
        call_id: Some("shell-1".into()),
        outputs: Some(vec![first.clone().into(), second.clone().into()]),
        max_output_length: Some(4096),
    });
    assert_eq!(content.type_name(), "shell_tool_result");
    let result = shell_result(&content);
    assert_eq!(result.call_id.as_deref(), Some("shell-1"));
    assert_eq!(shell_outputs(&content), [&first, &second]);
    assert_eq!(result.max_output_length, Some(4096));
}

#[test]
fn test_shell_tool_result_with_timeout() {
    let output = ShellOutput {
        stdout: Some("partial".into()),
        timed_out: Some(true),
        ..ShellOutput::default()
    };
    let content = Content::shell_result("shell-t", vec![output.into()]);
    assert_eq!(content.type_name(), "shell_tool_result");
    let restored = reread(&content);
    assert_eq!(shell_outputs(&restored)[0].timed_out, Some(true));
    assert_eq!(shell_outputs(&restored)[0].exit_code, None);
}

#[test]
fn test_shell_command_output_content_creation() {
    let content = Content::from(ShellOutput {
        stdout: Some("hello\n".into()),
        stderr: Some("warn\n".into()),
        exit_code: Some(0),
        timed_out: Some(false),
    });
    let expected = json!({"type": "shell_command_output", "stdout": "hello\n", "stderr": "warn\n",
        "exit_code": 0, "timed_out": false, "additional_properties": {}});
    assert_eq!(Value::Object(content.to_json()), expected);
}

#[test]
fn test_shell_content_serialization_roundtrip() {
    let mut content = Content::shell_call("shell-r", ["echo hello"]);
    if let ContentKind::ShellCall(call) = &mut content.kind {
        call.timeout_ms = Some(30000);
        call.status = Some("completed".into());
    }
    let restored = reread(&content);
    assert_eq!(restored.type_name(), "shell_tool_call");
    let call = shell_call(&restored);
    assert_eq!(call.call_id.as_deref(), Some("shell-r"));
    assert_eq!(call.commands.as_deref().unwrap(), ["echo hello"]);
    assert_eq!(call.timeout_ms, Some(30000));
    assert_eq!(call.status.as_deref(), Some("completed"));

    let output = ShellOutput {
        stdout: Some("hello\n".into()),
        exit_code: Some(0),
        timed_out: Some(false),
        ..ShellOutput::default()
    };
    let content = Content::from(ShellResult {
        call_id: Some("shell-r".into()),
        outputs: Some(vec![output.clone().into()]),
        max_output_length: Some(4096),
    });
    let restored = reread(&content);
    assert_eq!(restored.type_name(), "shell_tool_result");
    assert_eq!(shell_outputs(&restored), [&output]);
    let result = shell_result(&restored);
    assert_eq!(result.call_id.as_deref(), Some("shell-r"));
    assert_eq!(result.max_output_length, Some(4096));
}

fn check(id: &str) -> SafetyCheck {
    SafetyCheck {
        id: id.into(),
        ..SafetyCheck::default()
    }
}

#[test]
fn test_computer_tool_call_preserves_actions_and_pending_checks() {
    let checks = vec![SafetyCheck {
        id: "check-1".into(),
        code: Some("malicious_instructions".into()),
        message: Some("Review this page before continuing.".into()),
    }];
    let actions = vec![
        json!({"type": "click", "x": 12, "y": 30}),
        json!({"type": "keypress", "keys": ["CTRL", "A"]}),
    ];
    let mut content = Content::computer_call("cu_1", "call_1", actions.clone()).unwrap();
    let call = content.as_computer_call_mut().unwrap();
    call.pending_safety_checks = Some(checks.clone());
    call.status = Some("completed".into());

    assert!(content.user_input_request);
    let call: &ComputerCall = content.as_computer_call().unwrap();
    assert_eq!(call.actions, actions);
    assert_eq!(call.pending_safety_checks, Some(checks));
    let data = content.to_json();
    assert!(!data.contains_key("acknowledged_safety_checks"));
    assert!(content.additional_properties.is_empty());
    assert_eq!(reread(&content), content);

    let message = Message::new(Role::ASSISTANT, vec![content.clone()]);
    let response = AgentResponse::new(vec![message]);
    assert!(response.user_input_requests().eq([&content]));
    let update = AgentResponseUpdate::new(vec![content.clone()]);
    assert!(update.user_input_requests().eq([&content]));
}

#[test]
fn test_computer_tool_result_preserves_screenshot_content() {
    for screenshot in [
        Content::data(b"png", "image/png"),
        Content::uri("https://example.com/screen.png", Some("image/png")).unwrap(),
        Content::hosted_file("file_1"),
    ] {
        let mut content = Content::computer_result("call_1", Some(screenshot.clone())).unwrap();
        let result = content.as_computer_result_mut().unwrap();
        result.acknowledged_safety_checks = Some(vec![check("check-1")]);

        let result: &ComputerResult = content.as_computer_result().unwrap();
        assert_eq!(result.screenshot.as_deref(), Some(&screenshot));
        assert!(content.additional_properties.is_empty());
        assert_eq!(reread(&content), content);
    }

    // Python writes a check without the keys that it does not have.
    let saved = read(json!({"type": "computer_tool_result", "call_id": "call_1",
        "acknowledged_safety_checks": [{"id": "check-1"}]}));
    let checks = &saved
        .as_computer_result()
        .unwrap()
        .acknowledged_safety_checks;
    assert_eq!(*checks, Some(vec![check("check-1")]));
}

#[test]
fn test_computer_tool_result_without_screenshot_round_trips() {
    let mut content = Content::computer_result("call_1", None).unwrap();
    let result = content.as_computer_result_mut().unwrap();
    result.acknowledged_safety_checks = Some(vec![check("check-1")]);

    assert_eq!(content.as_computer_result().unwrap().screenshot, None);
    assert!(!content.to_json().contains_key("screenshot"));
    assert_eq!(reread(&content), content);
}

#[test]
fn test_computer_tool_result_does_not_acknowledge_checks_by_default() {
    let image = Content::data(b"png", "image/png");
    let content = Content::computer_result("call_1", Some(image)).unwrap();
    let result = content.as_computer_result().unwrap();
    assert_eq!(result.acknowledged_safety_checks, None);
    assert!(!content.to_json().contains_key("acknowledged_safety_checks"));
}

#[test]
fn test_computer_tool_requires_valid_call_and_screenshot() {
    let error = Content::computer_call("cu_1", "call_1", Vec::new()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("at least one action"), "{error}");
    let text = Content::text("not an image");
    let error = Content::computer_result("call_1", Some(text)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("screenshot"), "{error}");
}

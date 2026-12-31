//! Tools of the program and of the service, and the choice between them.

use agent_framework_anthropic::request::{HostedMcpServer, code_interpreter, shell, web_search};
use agent_framework_core::{ChatOptions, Tool, ToolChoice};
use agent_framework_testkit::tool;
use serde_json::{Value, json};

use crate::requests::{body_of, map, with_tools, written_servers, written_tool, written_tools};

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Place {
    /// Location to get weather for
    location: String,
}

fn weather() -> Tool {
    let text = "Get weather for a location.";
    let run = async |it: Place| format!("Weather for {}", it.location);
    Tool::new("get_weather", text, run)
}

fn local_shell(name: &str) -> Tool {
    tool(name, &["command"], |it| {
        format!("executed: {}", it["command"])
    })
}

#[test]
fn test_prepare_tools_for_anthropic_tool() {
    let sent = written_tool(weather());
    assert_eq!(sent["type"], "custom");
    assert_eq!(sent["name"], "get_weather");
    assert_eq!(sent["description"], "Get weather for a location.");
    let location = &sent["input_schema"]["properties"]["location"];
    assert_eq!(location["description"], "Location to get weather for");
}

/// Python also takes one tool without a list. In Rust there is always a list.
#[test]
fn test_prepare_tools_for_anthropic_single_tool() {
    let sent = written_tool(weather());
    assert_eq!(
        (&sent["type"], &sent["name"]),
        (&json!("custom"), &json!("get_weather"))
    );
}

#[test]
fn test_prepare_tools_for_anthropic_web_search() {
    let expected = json!({"type": "web_search_20250305", "name": "web_search"});
    assert_eq!(written_tool(web_search()), expected);
}

#[test]
fn test_prepare_tools_for_anthropic_code_interpreter() {
    let expected = json!({"type": "code_execution_20250825", "name": "code_execution"});
    assert_eq!(written_tool(code_interpreter()), expected);
}

#[test]
fn test_prepare_tools_for_anthropic_shell_tool() {
    let sent = written_tool(local_shell("run_bash").with_kind("shell"));
    assert_eq!(sent, json!({"type": "bash_20250124", "name": "bash"}));
}

#[test]
fn test_prepare_tools_for_anthropic_shell_tool_custom_type() {
    let own = local_shell("run_bash").with_kind("shell");
    let sent = written_tool(own.with_property("type", "bash_20241022"));
    assert_eq!(sent, json!({"type": "bash_20241022", "name": "bash"}));
}

#[test]
fn test_prepare_tools_for_anthropic_shell_tool_does_not_mutate_name() {
    let own = local_shell("run_local_shell").with_kind("shell");
    assert_eq!(written_tool(own.clone())["name"], "bash");
    assert_eq!(own.name(), "run_local_shell");
}

/// A tool in Rust does not change, so the function gives the same tool with other facts. Its counts stay common.
#[test]
fn test_get_shell_tool_reuses_function_tool_instance() {
    let own = local_shell("run_shell");
    let changed = shell(own.clone()).unwrap();
    let changed = changed.change(|spec| spec.description = "Run local bash".into());
    let changed = changed.needs_approval();
    let spec = changed.spec();
    assert_eq!(spec.name, "run_shell");
    assert_eq!(spec.kind.as_deref(), Some("shell"));
    assert_eq!(spec.description, "Run local bash");
    assert!(spec.needs_approval);
}

#[test]
fn test_prepare_tools_for_anthropic_mcp_tool() {
    let sent = written_servers(HostedMcpServer::new("test-mcp", "https://example.com/mcp"));
    let expected = json!([{"type": "url", "name": "test-mcp", "url": "https://example.com/mcp"}]);
    assert_eq!(Value::from(sent), expected);
}

#[test]
fn test_prepare_tools_for_anthropic_mcp_with_auth() {
    let server = HostedMcpServer::new("test-mcp", "https://example.com/mcp");
    let server = server.authorization_token("Bearer token123");
    let sent = written_servers(server);
    assert_eq!(sent[0]["authorization_token"], "Bearer token123");
}

fn open_tool() -> Value {
    json!({"type": "custom", "name": "custom_tool", "description": "A custom tool"})
}

#[test]
fn test_prepare_tools_for_anthropic_dict_tool() {
    let sent = written_tools(vec![Tool::service(map(open_tool()))]);
    assert_eq!(sent, [open_tool()]);
}

/// Python also takes one tool without a list. In Rust there is always a list, also in the open options.
#[test]
fn test_prepare_tools_for_anthropic_single_dict_tool() {
    let sent = body_of(crate::requests::open(json!({"tools": [open_tool()]})));
    assert_eq!(sent["tools"], json!([open_tool()]));
}

#[test]
fn test_prepare_tools_for_anthropic_none() {
    let sent = body_of(ChatOptions::default());
    let fields = ["tools", "tool_choice", "mcp_servers"];
    assert!(fields.iter().all(|key| sent.get(key).is_none()), "{sent}");
}

#[test]
fn test_get_mcp_tool_with_allowed_tools() {
    let server = HostedMcpServer::new("Test Server", "https://example.com/mcp");
    let tool = Tool::from(server.allowed_tools(["tool1", "tool2"]));
    let expected = json!({
        "type": "mcp", "server_label": "Test_Server", "server_url": "https://example.com/mcp",
        "allowed_tools": ["tool1", "tool2"],
    });
    assert_eq!(service_json(&tool), expected);
}

#[test]
fn test_get_mcp_tool_without_allowed_tools() {
    let tool = Tool::from(HostedMcpServer::new(
        "Test Server",
        "https://example.com/mcp",
    ));
    let expected = json!({
        "type": "mcp", "server_label": "Test_Server", "server_url": "https://example.com/mcp",
    });
    assert_eq!(service_json(&tool), expected);
}

fn service_json(tool: &Tool) -> Value {
    match tool.runner() {
        agent_framework_core::ToolRunner::Service(json) => Value::Object(json.as_ref().clone()),
        _ => panic!("{} is not a tool of the service", tool.name()),
    }
}

#[test]
fn test_prepare_tools_mcp_with_allowed_tools() {
    let sent = written_servers(Tool::service(map(json!({
        "type": "mcp", "server_label": "test_server", "server_url": "https://example.com/mcp",
        "allowed_tools": ["tool1", "tool2"],
    }))));
    assert_eq!(sent.len(), 1);
    let expected = json!({"allowed_tools": ["tool1", "tool2"]});
    assert_eq!(sent[0]["tool_configuration"], expected);
}

/// The choice as the service gets it, with one tool.
fn choice(choice: impl Into<Option<ToolChoice>>, several: Option<bool>) -> Value {
    let mut sent = body_of(ChatOptions {
        tool_choice: choice.into(),
        allow_multiple_tool_calls: several,
        ..with_tools(vec![tool("test_func", &[], |_| "test".into())])
    });
    assert!(sent.get("allow_multiple_tool_calls").is_none());
    sent["tool_choice"].take()
}

#[test]
fn test_tool_choice_auto_with_allow_multiple() {
    let expected = json!({"type": "auto", "disable_parallel_tool_use": true});
    assert_eq!(choice(ToolChoice::AUTO, Some(false)), expected);
}

#[test]
fn test_tool_choice_required_any() {
    assert_eq!(choice(ToolChoice::REQUIRED, None), json!({"type": "any"}));
}

#[test]
fn test_tool_choice_required_specific_function() {
    let expected = json!({"type": "tool", "name": "test_func"});
    assert_eq!(choice(ToolChoice::function("test_func"), None), expected);
}

#[test]
fn test_tool_choice_none() {
    assert_eq!(choice(ToolChoice::NONE, None), json!({"type": "none"}));
}

#[test]
fn test_tool_choice_required_allows_parallel_use() {
    let expected = json!({"type": "any", "disable_parallel_tool_use": false});
    assert_eq!(choice(ToolChoice::REQUIRED, Some(true)), expected);
}

#[test]
fn test_prepare_options_with_tool_choice_auto() {
    let sent = body_of(ChatOptions {
        tool_choice: Some(ToolChoice::AUTO),
        allow_multiple_tool_calls: Some(false),
        ..ChatOptions::default()
    });
    let expected = json!({"type": "auto", "disable_parallel_tool_use": true});
    assert_eq!(sent["tool_choice"], expected);
    assert!(sent.get("allow_multiple_tool_calls").is_none());
}

#[test]
fn test_prepare_options_allow_multiple_tool_calls_without_tool_choice() {
    let expected = json!({"type": "auto", "disable_parallel_tool_use": true});
    assert_eq!(choice(None, Some(false)), expected);
}

fn choice_alone(choice: ToolChoice) -> Value {
    let options = ChatOptions {
        tool_choice: Some(choice),
        ..ChatOptions::default()
    };
    body_of(options)["tool_choice"].take()
}

#[test]
fn test_prepare_options_with_tool_choice_required() {
    let expected = json!({"type": "tool", "name": "get_weather"});
    assert_eq!(choice_alone(ToolChoice::function("get_weather")), expected);
}

#[test]
fn test_prepare_options_with_tool_choice_none() {
    assert_eq!(choice_alone(ToolChoice::NONE), json!({"type": "none"}));
}

#[test]
fn test_prepare_options_with_tools() {
    assert_eq!(written_tools(vec![weather()]).len(), 1);
}

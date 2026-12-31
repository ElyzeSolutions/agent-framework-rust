use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatOptions, Tool, ToolChoice};
use agent_framework_foundry::FoundryAgentClient;
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::agents::{agent_client, body_with, function, named, reference, rest_of};
use crate::foundry::raw_tool;
use crate::requests::{Service, hello, open, with_tools};

const TOOLS: &str = "cannot be sent when an agent is specified";
const OWNED: &str = "owns tool selection server-side";

fn preview(is_allowed: bool) -> FoundryAgentClient {
    let client = named(&Service::new()).allow_preview(is_allowed);
    client.build().unwrap()
}

/// The body without the common parts, and the warnings about it.
fn seen(client: &FoundryAgentClient, options: ChatOptions) -> (Value, Vec<String>) {
    let logs = Logs::start();
    let body = rest_of(body_with(client, options));
    for key in ["tools", "tool_choice", "parallel_tool_calls"] {
        assert_eq!(body.get(key), None);
    }
    (body, logs.warnings())
}

fn count(warnings: &[String], text: &str) -> usize {
    warnings.iter().filter(|it| it.contains(text)).count()
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_validates_tools() {
    let client = agent_client(&Service::new());
    let refused = |options| {
        let error = client.prepare(&hello(options)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidType);
        let text = "Only FunctionTool objects are accepted";
        assert!(error.message().contains(text), "{error}");
    };
    let bad = json!({"type": "function", "function": {"name": "bad"}});
    refused(open(json!({"tools": [bad]})));
    refused(with_tools(vec![raw_tool(json!({"type": "web_search"}))]));
    let search: Tool = agent_framework_foundry::tools::WebSearch::default().into();
    refused(with_tools(vec![function(), search]));
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_accepts_function_tools() {
    let (body, _) = seen(&preview(false), with_tools(vec![function()]));
    assert_eq!(body, json!({"agent_reference": reference()}));
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_strips_client_side_fields() {
    let options = ChatOptions {
        tool_choice: Some(ToolChoice::AUTO),
        ..with_tools(vec![function()])
    };
    let (body, warnings) = seen(&preview(false), options);
    assert_eq!(body, json!({"agent_reference": reference()}));
    assert_eq!(count(&warnings, TOOLS), 1);
}

#[test]
fn test_raw_foundry_agent_chat_client_warns_when_explicit_tool_control_is_ignored() {
    for is_preview in [false, true] {
        let options = ChatOptions {
            tool_choice: Some(ToolChoice::NONE),
            allow_multiple_tool_calls: Some(false),
            ..ChatOptions::default()
        };
        let (_, warnings) = seen(&preview(is_preview), options);
        let [warning] = <[_; 1]>::try_from(warnings).unwrap();
        assert!(warning.contains(OWNED), "{warning}");
        assert!(warning.contains("\"tool_choice\""), "{warning}");
        assert!(warning.contains("allow_multiple_tool_calls"), "{warning}");
        let options = ChatOptions {
            tool_choice: Some(ToolChoice::AUTO.only(["one"]).unwrap()),
            ..with_tools(vec![function()])
        };
        let (_, warnings) = seen(&preview(is_preview), options);
        assert_eq!(count(&warnings, OWNED), 1);
    }
}

#[test]
fn test_raw_foundry_agent_chat_client_does_not_warn_for_framework_default_tool_choice() {
    for is_preview in [false, true] {
        let options = ChatOptions {
            tool_choice: Some(ToolChoice::AUTO),
            ..ChatOptions::default()
        };
        let (_, warnings) = seen(&preview(is_preview), options);
        assert_eq!(warnings, [""; 0]);
    }
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_strips_tools_when_allow_preview() {
    let options = ChatOptions {
        model: Some("gpt-4.1".into()),
        ..with_tools(vec![function()])
    };
    let (body, warnings) = seen(&preview(true), options);
    assert_eq!(body, json!({"model": "gpt-4.1"}));
    assert_eq!(count(&warnings, TOOLS), 1);
}

#[test]
fn test_raw_foundry_agent_chat_client_prepare_options_no_tool_warning_when_no_tools() {
    let (_, warnings) = seen(&preview(false), ChatOptions::default());
    assert_eq!(count(&warnings, TOOLS), 0);
}

//! Tools that the service runs.

use std::collections::BTreeMap;

use agent_framework_core::{ChatOptions, ToolChoice};
use agent_framework_openai::request::{
    CodeInterpreter, FileSearch, HostedMcpServer, ImageGeneration, McpApproval, UserLocation,
    WebSearch, computer,
};
use serde_json::{Value, json};

use crate::requests::{Service, body_of, client_of, hello, one_tool, send, with_tools};

fn texts(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|&text| text.to_owned()).collect()
}

fn server(name: &str) -> HostedMcpServer {
    HostedMcpServer {
        name: name.into(),
        url: "https://mcp.example".into(),
        ..HostedMcpServer::default()
    }
}

#[test]
fn test_openai_chat_client_tool_methods_return_dict() {
    let code = one_tool(CodeInterpreter::default());
    assert_eq!(
        code,
        json!({"type": "code_interpreter", "container": {"type": "auto"}})
    );
    assert_eq!(
        one_tool(WebSearch::default()),
        json!({"type": "web_search"})
    );
}

#[test]
fn test_web_search_tool_with_location() {
    let search = WebSearch {
        user_location: Some(UserLocation {
            city: Some("Seattle".into()),
            country: Some("US".into()),
            region: Some("WA".into()),
            timezone: Some("America/Los_Angeles".into()),
        }),
        ..WebSearch::default()
    };
    let sent = body_of(ChatOptions {
        tool_choice: Some(ToolChoice::AUTO),
        ..with_tools(vec![search.into()])
    });
    let location = json!({
        "type": "approximate",
        "city": "Seattle",
        "country": "US",
        "region": "WA",
        "timezone": "America/Los_Angeles",
    });
    assert_eq!(
        sent["tools"],
        json!([{"type": "web_search", "user_location": location}])
    );
    assert_eq!(sent["tool_choice"], "auto");
}

#[test]
fn test_code_interpreter_tool_variations() {
    let container = |container: Value| json!({"type": "code_interpreter", "container": container});
    let code = one_tool(CodeInterpreter::default());
    assert_eq!(code, container(json!({"type": "auto"})));
    let with_files = one_tool(CodeInterpreter {
        file_ids: texts(&["file1", "file2"]),
        ..CodeInterpreter::default()
    });
    let expected = json!({"type": "auto", "file_ids": ["file1", "file2"]});
    assert_eq!(with_files, container(expected));
}

#[test]
fn test_hosted_file_search_tool_validation() {
    let search = one_tool(FileSearch {
        vector_store_ids: texts(&["vs_123"]),
        ..FileSearch::default()
    });
    assert_eq!(
        search,
        json!({"type": "file_search", "vector_store_ids": ["vs_123"]})
    );
}

#[test]
fn test_get_computer_tool_uses_non_preview_type() {
    assert_eq!(one_tool(computer()), json!({"type": "computer"}));
}

#[test]
fn test_prepare_tools_for_openai_with_mcp() {
    let names = || texts(&["tool_a", "tool_b"]);
    let sent = one_tool(HostedMcpServer {
        allowed_tools: Some(names()),
        headers: BTreeMap::from([("X-Test".into(), "yes".into())]),
        approval: Some(McpApproval::Tools {
            always: names(),
            never: Vec::new(),
        }),
        ..server("My_MCP")
    });
    assert_eq!(
        sent,
        json!({
            "type": "mcp",
            "server_label": "My_MCP",
            "server_url": "https://mcp.example",
            "headers": {"X-Test": "yes"},
            "allowed_tools": ["tool_a", "tool_b"],
            "require_approval": {"always": {"tool_names": ["tool_a", "tool_b"]}},
        })
    );
}

#[test]
fn test_get_mcp_tool_merges_both_approval_lists() {
    let sent = one_tool(HostedMcpServer {
        approval: Some(McpApproval::Tools {
            always: texts(&["dangerous_tool"]),
            never: texts(&["safe_tool"]),
        }),
        ..server("MCP")
    });
    assert_eq!(
        sent["require_approval"],
        json!({
            "always": {"tool_names": ["dangerous_tool"]},
            "never": {"tool_names": ["safe_tool"]},
        })
    );
}

#[test]
fn test_get_mcp_tool_preserves_allowed_tools_in_request() {
    for allowed in [None, Some(Vec::new()), Some(texts(&["read_only"]))] {
        let tool = HostedMcpServer {
            allowed_tools: allowed.clone(),
            headers: BTreeMap::from([("Authorization".into(), "Bearer test-token".into())]),
            approval: Some(McpApproval::Never),
            ..server("Docs MCP")
        };
        let mut expected = json!({
            "type": "mcp",
            "server_label": "Docs_MCP",
            "server_url": "https://mcp.example",
            "headers": {"Authorization": "Bearer test-token"},
            "require_approval": "never",
        });
        if let Some(allowed) = allowed {
            expected["allowed_tools"] = json!(allowed);
        }
        let service = Service::new();
        let _ = send(&client_of(&service), hello(with_tools(vec![tool.into()])));
        assert_eq!(service.body()["tools"], json!([expected]));
    }
}

#[test]
fn test_prepare_tools_for_openai_with_image_generation_options() {
    let sent = one_tool(ImageGeneration {
        output_format: Some("png".into()),
        size: Some("1024x1024".into()),
        quality: Some("high".into()),
        ..ImageGeneration::default()
    });
    assert_eq!(
        sent,
        json!({
            "type": "image_generation",
            "output_format": "png",
            "size": "1024x1024",
            "quality": "high",
        })
    );
}

#[test]
fn test_prepare_tools_for_openai_with_custom_image_generation_model() {
    let sent = one_tool(ImageGeneration {
        model: Some("custom-image-model".into()),
        ..ImageGeneration::default()
    });
    assert_eq!(
        sent,
        json!({"type": "image_generation", "model": "custom-image-model"})
    );
}

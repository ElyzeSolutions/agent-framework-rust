use agent_framework_core::Tool;
use agent_framework_core::types::ErrorKind;
use agent_framework_foundry::tools::{BingCustomSearch, BingSettings, CodeInterpreter};
use serde_json::{Value, json};

use crate::foundry::{body_of, raw_tool, sent_tool};
use crate::requests::{hello, open};

/// The tool as the service gets it, from the list of tools and from the open option.
fn sent(tool: Value) -> Value {
    let options = open(json!({"tools": [tool]}));
    let open = body_of(&hello(options)).unwrap()["tools"][0].take();
    let sent = sent_tool(raw_tool(tool)).unwrap();
    assert_eq!(sent, open);
    sent
}

fn refused(tool: Value, texts: [&str; 2]) {
    let error = sent_tool(raw_tool(tool.clone())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    for text in texts {
        assert!(error.message().contains(text), "{error}");
    }
    let open = body_of(&hello(open(json!({"tools": [tool]}))));
    assert_eq!(open.unwrap_err().message(), error.message());
}

#[test]
fn test_prepare_tools_for_openai_strips_extraneous_name_from_foundry_mcp_tool() {
    let tool = sent(json!({
        "type": "mcp",
        "server_label": "githubmcp",
        "server_url": "https://api.githubcopilot.com/mcp",
        "project_connection_id": "githubmcp",
        "name": "githubmcp",
    }));
    let expected = json!({
        "type": "mcp",
        "server_label": "githubmcp",
        "server_url": "https://api.githubcopilot.com/mcp",
        "project_connection_id": "githubmcp",
    });
    assert_eq!(tool, expected);
}

#[test]
fn test_prepare_tools_for_openai_strips_read_model_fields_from_hosted_code_interpreter() {
    let container = json!({"file_ids": [], "type": "auto"});
    let tool = sent(json!({
        "type": "code_interpreter",
        "name": "code_interpreter_t6bbtm",
        "description": "Hosted tool read model description",
        "container": container,
    }));
    assert_eq!(
        tool,
        json!({"type": "code_interpreter", "container": container})
    );
}

#[test]
fn test_prepare_tools_for_openai_injects_default_container_for_code_interpreter_dict() {
    let tool = sent(json!({"type": "code_interpreter", "name": "code_interpreter_t6bbtm"}));
    let expected = json!({"type": "code_interpreter", "container": {"type": "auto"}});
    assert_eq!(tool, expected);
}

#[test]
fn test_prepare_tools_for_openai_injects_default_container_for_code_interpreter_sdk_instance() {
    let tool = raw_tool(json!({"type": "code_interpreter", "name": "code_interpreter"}));
    let expected = json!({"type": "code_interpreter", "container": {"type": "auto"}});
    assert_eq!(sent_tool(tool.clone()).unwrap(), expected);
    // The tool of the program stays as it is.
    assert_eq!(tool.to_json()["name"], "code_interpreter");
}

#[test]
fn test_prepare_tools_for_openai_preserves_existing_code_interpreter_container() {
    let container = json!({"file_ids": ["file_123"], "type": "auto"});
    let tool = sent(json!({"type": "code_interpreter", "container": container}));
    assert_eq!(tool["container"], container);
    let tool = sent(json!({"type": "code_interpreter", "container": "cntr_1"}));
    assert_eq!(tool["container"], "cntr_1");
}

#[test]
fn test_prepare_tools_for_openai_rejects_file_search_without_vector_store_ids() {
    let texts = ["vector_store_ids", "file_search"];
    refused(json!({"type": "file_search", "name": "fs"}), texts);
    refused(
        json!({"type": "file_search", "vector_store_ids": []}),
        texts,
    );
}

#[test]
fn test_prepare_tools_for_openai_rejects_mcp_without_server_destination() {
    let texts = ["server_url", "project_connection_id"];
    refused(json!({"type": "mcp", "server_label": "orphan"}), texts);
}

#[test]
fn test_prepare_tools_for_openai_accepts_mcp_with_only_project_connection_id() {
    let tool = json!({
        "type": "mcp",
        "server_label": "githubmcp",
        "project_connection_id": "githubmcp",
    });
    assert_eq!(sent(tool.clone()), tool);
}

#[test]
fn test_prepare_tools_for_openai_strips_name_from_non_function_hosted_tool_dicts() {
    let search = sent(json!({
        "type": "file_search",
        "name": "file_search_tool_123",
        "description": "hosted tool decoration",
        "vector_store_ids": ["vs_123"],
    }));
    let expected = json!({"type": "file_search", "vector_store_ids": ["vs_123"]});
    assert_eq!(search, expected);
    let search = sent(json!({
        "type": "web_search",
        "name": "web_search_tool_456",
        "description": "hosted tool decoration",
    }));
    assert_eq!(search, json!({"type": "web_search"}));
}

#[test]
fn test_prepare_tools_for_openai_serializes_bing_custom_search_tool() {
    let settings = BingSettings {
        market: Some("zh-TW".into()),
        ..BingSettings::default()
    };
    let tool = sent_tool(Tool::from(BingCustomSearch {
        connection_id: "/subscriptions/x/connections/bing".into(),
        instance_name: "inst".into(),
        settings,
    }));
    let configuration = json!({
        "project_connection_id": "/subscriptions/x/connections/bing",
        "instance_name": "inst",
        "market": "zh-TW",
    });
    let expected = json!({
        "type": "bing_custom_search_preview",
        "bing_custom_search_preview": {"search_configurations": [configuration]},
    });
    assert_eq!(tool.unwrap(), expected);
}

#[test]
fn test_prepare_tools_for_openai_serializes_code_interpreter_with_auto_param() {
    let tool = sent_tool(Tool::try_from(CodeInterpreter::default()).unwrap());
    let expected = json!({"type": "code_interpreter", "container": {"type": "auto"}});
    assert_eq!(tool.unwrap(), expected);
}

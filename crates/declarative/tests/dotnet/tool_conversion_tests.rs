use agent_framework_core::{Tool, ToolRunner};
use agent_framework_declarative::{AllowedValues, ToolDefinition};
use agent_framework_testkit::tool;
use serde_json::{Value as Json, json};

use crate::kit::{EVERYTHING, factory, service, tool_of};
use crate::support::read;

fn server(fields: &Json) -> ToolDefinition {
    let mut json = json!({
        "kind": "mcp",
        "serverName": "review",
        "connection": {"kind": "AnonymousConnection", "endpoint": "https://example.invalid/mcp"},
    });
    let own = json.as_object_mut().unwrap();
    own.extend(fields.as_object().unwrap().clone());
    ToolDefinition::from_value(&json.into(), &AllowedValues::none()).unwrap()
}

fn named(tool: &Tool) -> (&str, &str) {
    (tool.name(), &tool.spec().description)
}

#[test]
fn as_hosted_mcp_server_tool_approval_mode_preserves_global_policy() {
    for (mode, expected) in [("always", "always"), ("never", "never")] {
        let json = service(&server(&json!({"approvalMode": {"kind": mode}})));
        assert_eq!(json["require_approval"], expected);
    }
}

#[test]
fn create_hosted_mcp_tool_preserves_per_tool_policy_and_allowed_tools() {
    let expected = json!({
        "type": "mcp",
        "server_label": "PersonInfoTool",
        "server_url": "https://my-mcp-endpoint.com/api",
        "server_description": "Get information about a person.",
        "allowed_tools": ["GetPersonInfo", "UpdatePersonInfo", "DeletePersonInfo"],
        "require_approval": {
            "always": {"tool_names": ["UpdatePersonInfo", "DeletePersonInfo"]},
            "never": {"tool_names": ["GetPersonInfo"]},
        },
    });
    assert_eq!(service(&tool_of(EVERYTHING, "mcp")), expected);
}

#[test]
fn create_hosted_mcp_tool_leaves_omitted_metadata_unset() {
    let json = service(&server(&json!({"approvalMode": "always"})));
    let expected = json!({
        "type": "mcp",
        "server_label": "review",
        "server_url": "https://example.invalid/mcp",
        "require_approval": "always",
    });
    assert_eq!(json, expected);
}

#[test]
fn as_hosted_mcp_server_tool_approval_mode_omitted_lists_do_not_add_tools() {
    let mode = json!({"kind": "HostedMcpServerToolRequireSpecificApprovalMode"});
    let json = service(&server(&json!({"approvalMode": mode})));
    assert_eq!(json.get("require_approval"), None);
}

#[test]
fn create_hosted_mcp_tool_rejects_invalid_connection() {
    let connection = json!({"kind": "AnonymousConnection", "endpoint": ""});
    let tool = server(&json!({"connection": connection}));
    let error = factory().tool_of(&tool).unwrap_err().to_string();
    assert!(error.contains("endpoint"), "{error}");
}

#[test]
fn create_or_get_ai_tool_reuses_matching_function_otherwise_creates_declaration() {
    let definition: ToolDefinition = read!(ToolDefinition, {"kind": "function", "name": "Lookup", "description": "Find a report"});
    let matching = tool("Lookup", &[], |_| "match".to_owned());
    let other = tool("Other", &[], |_| "other".to_owned());
    let factory = factory().binding("Other", other);
    let fallback = factory.tool_of(&definition).unwrap();
    assert!(matches!(fallback.runner(), ToolRunner::Host));
    assert_eq!(named(&fallback), ("Lookup", "Find a report"));
    let schema = json!({"type": "object", "properties": {}});
    assert_eq!(*fallback.spec().parameters, schema);

    let found = factory.binding("Lookup", matching).tool_of(&definition);
    let found = found.unwrap();
    assert!(matches!(found.runner(), ToolRunner::Local(_)));
    assert_eq!(found.name(), "Lookup");
}

#[test]
fn create_or_get_ai_tool_preserves_declared_input_schema() {
    let parameters = json!({"properties": {"id": {"type": "number", "description": "Report ID"}}});
    let definition: ToolDefinition =
        read!(ToolDefinition, {"kind": "function", "name": "Lookup", "parameters": parameters});
    let made = factory().tool_of(&definition).unwrap();
    let id = json!({"type": "number", "description": "Report ID"});
    assert_eq!(made.spec().parameters["properties"]["id"], id);
}

#[test]
fn create_file_search_tool_omitted_options_do_not_set_provider_constraints() {
    let json = service(&read!(ToolDefinition, {"kind": "fileSearch"}));
    assert_eq!(json, json!({"type": "file_search", "vector_store_ids": []}));
}

#[test]
fn create_file_search_tool_forwards_limit_and_vector_store_order() {
    let json = service(&read!(ToolDefinition, {
        "kind": "fileSearch",
        "maximumResultCount": 5,
        "vectorStoreIds": ["store-two", "store-one"],
    }));
    assert_eq!(json["max_num_results"], 5);
    assert_eq!(json["vector_store_ids"], json!(["store-two", "store-one"]));
}

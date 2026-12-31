//! Calls of a tool on an MCP server: what the server gets, what a person sees, and what the state keeps.

use std::collections::BTreeSet;

use agent_framework_core::types::Content;
use agent_framework_declarative::{
    McpToolApprovalRequest, McpToolHandler, ToolApprovalResponse, WorkflowFactory,
};
use agent_framework_workflows::CheckpointStorage as _;
use serde_json::{Value as Json, json};

use crate::support::flow::{Flow, Ran, after};
use crate::support::mcp::StubMcp;

/// Calls the tool with these fields. `Local.secret` and an old `Local.Result` are there before.
fn flow(handler: impl McpToolHandler + 'static, fields: Json) -> Flow {
    let mut action = json!({
        "kind": "InvokeMcpTool",
        "serverUrl": "https://mcp.example.com",
        "toolName": "test_tool",
        "output": {"result": "Local.Result"},
    });
    let Json::Object(fields) = fields else {
        panic!("the fields must be an object")
    };
    action.as_object_mut().unwrap().extend(fields);
    let actions = after(json!({"Local.secret": "one"}), json!([action]));
    let factory = WorkflowFactory::new().mcp_tool_handler(handler);
    Flow::with(factory, json!({"actions": actions}))
}

async fn result(outputs: Vec<Content>) -> Json {
    let ran = flow(StubMcp::new(outputs), json!({})).run(json!({})).await;
    ran.get("Local.Result").clone()
}

fn question(ran: &Ran) -> McpToolApprovalRequest {
    ran.requests().remove(0)
}

fn secret(needs_approval: bool) -> Json {
    json!({
        "requireApproval": needs_approval,
        "headers": {"Authorization": "Bearer super-secret-token"},
    })
}

/// A person sees the names of the headers and no value. The saved run has no value, too.
#[tokio::test]
async fn invoke_mcp_tool_approval_request_excludes_transport_headers_async() {
    let flow = flow(StubMcp::text("done"), secret(true));
    let question = question(&flow.run(json!({})).await);
    assert_eq!(question.header_names, ["Authorization"]);
    let shown = format!("{question:?} {}", json!(question));
    assert!(!shown.contains("super-secret-token"), "{shown}");
    let saved = flow.storage.latest(flow.workflow.name()).await.unwrap();
    let saved = serde_json::to_string(&saved.unwrap()).unwrap();
    assert!(!saved.contains("super-secret-token"), "{saved}");
}

#[tokio::test]
async fn invoke_mcp_tool_invocation_forwards_headers_to_transport_async() {
    let server = StubMcp::text("done");
    flow(server.clone(), secret(false)).run(json!({})).await;
    let headers = server.one().headers;
    assert_eq!(headers.len(), 1);
    assert_eq!(headers[0].1, "Bearer super-secret-token");
}

#[tokio::test]
async fn invoke_mcp_tool_approved_capture_response_forwards_headers_to_transport_async() {
    let server = StubMcp::text("done");
    let flow = flow(server.clone(), secret(true));
    let id = question(&flow.run(json!({})).await).request_id;
    assert_eq!(server.got().len(), 0);
    flow.answer(&id, ToolApprovalResponse::approve()).await;
    assert_eq!(server.one().headers[0].1, "Bearer super-secret-token");
}

#[tokio::test]
async fn invoke_mcp_tool_execute_with_json_array_result_async() {
    let got = result(vec![Content::text("[1, 2, 3]")]).await;
    assert_eq!(got, json!([[1, 2, 3]]));
}

/// Without a result the variable keeps its value, as in Python.
#[tokio::test]
async fn invoke_mcp_tool_execute_with_empty_output_async() {
    assert_eq!(result(Vec::new()).await, Json::Null);
    assert_eq!(result(vec![Content::text("")]).await, json!([""]));
}

#[tokio::test]
async fn invoke_mcp_tool_execute_with_multiple_content_types_async() {
    let uri = "data:image/png;base64,iVBORw0KGgo=";
    let parts = vec![
        Content::text("Some text"),
        Content::text("{\"key\": \"value\"}"),
        Content::uri(uri, Some("image/png")).unwrap(),
    ];
    assert_eq!(
        result(parts).await,
        json!(["Some text", {"key": "value"}, uri])
    );
}

/// The name that asks for all tools goes to the handler as each other name.
#[tokio::test]
async fn invoke_mcp_tool_execute_with_reserved_list_tools_name_async() {
    let server = StubMcp::text("{\"tools\":[]}");
    let flow = flow(server.clone(), json!({"toolName": "tools/list"}));
    let ran = flow.run(json!({})).await;
    assert_eq!(server.one().tool_name, "tools/list");
    assert_eq!(ran.get("Local.Result"), &json!([{"tools": []}]));
}

#[tokio::test]
async fn invoke_mcp_tool_emits_unique_request_id_per_invocation_async() {
    let flow = flow(StubMcp::text("done"), json!({"requireApproval": true}));
    let mut ids = BTreeSet::new();
    for _ in 0..3 {
        ids.insert(question(&flow.run(json!({})).await).request_id);
    }
    assert_eq!(ids.len(), 3);
}

/// An empty field is the same as no field: the call has no label and no conversation, and asks nobody.
#[tokio::test]
async fn invoke_mcp_tool_execute_with_empty_server_label_async() {
    for empty in [json!(""), json!(null)] {
        let server = StubMcp::text("done");
        let fields = json!({
            "serverLabel": empty,
            "conversationId": empty,
            "requireApproval": empty,
            "arguments": null,
        });
        let ran = flow(server.clone(), fields).run(json!({})).await;
        let call = server.one();
        assert_eq!(call.server_label, None);
        assert_eq!(call.arguments, serde_json::Map::new());
        assert_eq!(ran.get("Local.Result"), &json!(["done"]));
        assert_eq!(
            ran.get("System.conversations").as_object().unwrap().len(),
            1
        );
    }
}

/// A yes for another question calls nothing, and the right one still counts.
#[tokio::test]
async fn invoke_mcp_tool_capture_response_with_non_matching_approval_id_async() {
    let server = StubMcp::text("done");
    let flow = flow(server.clone(), json!({"requireApproval": true}));
    let id = question(&flow.run(json!({})).await).request_id;
    let yes = ToolApprovalResponse::approve;
    assert!(flow.try_answer("another", yes()).await.is_err());
    assert_eq!(server.got().len(), 0);
    flow.answer(&id, yes()).await;
    assert_eq!(server.got().len(), 1);
}

//! What a person reads before a tool of an MCP server runs.

use agent_framework_core::types::SET_BY_THE_PROGRAM;
use agent_framework_declarative::{McpToolApprovalRequest, ToolApprovalResponse, WorkflowFactory};
use agent_framework_mcp::McpServer;
use serde_json::{Value, json};

use crate::support::flow::Flow;
use crate::support::mcp::{McpSite, StubMcp};

/// A definition with one call of `remember`.
fn definition(site: &McpSite, fields: Value) -> Value {
    let mut action = json!({
        "kind": "InvokeMcpTool",
        "id": "remember",
        "serverUrl": site.url(),
        "toolName": "remember",
        "headers": {"X-Test": "same-config"},
    });
    let Value::Object(fields) = fields else {
        panic!("the fields must be an object")
    };
    action.as_object_mut().unwrap().extend(fields);
    json!({"name": "mcp", "actions": [action]})
}

fn reviewed() -> Value {
    json!({"include_drafts": true, "document_id": "doc-1"})
}

/// The value that the program sets goes out, and the person knew it before.
#[tokio::test]
async fn a_question_names_the_values_that_the_program_sets() {
    let site = McpSite::start().await;
    *site.declared.lock().unwrap() =
        json!({"include_drafts": {"type": "boolean"}, "document_id": {"type": "string"}});
    let handler = site.handler().choose_server(|call| async move {
        let server = McpServer::http("docs", call.server_url);
        Ok(Some(server.force_value("document_id", "doc-7")))
    });
    let fields = json!({
        "toolName": "publish",
        "arguments": reviewed(),
        "requireApproval": true,
        "output": {"result": "Local.Result", "autoSend": false},
    });
    let factory = WorkflowFactory::new().mcp_tool_handler(handler);
    let flow = Flow::with(factory, definition(&site, fields));
    let ran = flow.run(json!({})).await;
    let question = ran.requests::<McpToolApprovalRequest>().remove(0);
    let names = question.forced_arguments.as_ref().unwrap();
    assert!(names.iter().eq(["document_id"]));
    let shown = json!({"include_drafts": true, "document_id": SET_BY_THE_PROGRAM});
    assert_eq!(Value::from(question.shown_arguments()), shown);
    assert_eq!(question.note(), None);
    // Nothing went to the server for the question.
    assert_eq!(site.calls(), [0; 0]);
    let yes = ToolApprovalResponse::approve();
    flow.answer(&question.request_id, yes).await;
    let sent = json!({"include_drafts": true, "document_id": "doc-7"});
    assert_eq!(site.arguments(), [sent]);
}

/// A handler of a program says nothing about its values, or the question comes from an older version.
#[tokio::test]
async fn a_question_says_that_the_program_can_change_the_arguments() {
    let site = McpSite::start().await;
    let fields = json!({"toolName": "publish", "arguments": reviewed(), "requireApproval": true});
    let factory = WorkflowFactory::new().mcp_tool_handler(site.handler());
    let ran = Flow::with(factory, definition(&site, fields.clone()))
        .run(json!({}))
        .await;
    let question = ran.requests::<McpToolApprovalRequest>().remove(0);
    // The ready handler makes the server itself, so it knows that nothing changes.
    assert_eq!(question.forced_arguments, Some([].into()));
    assert_eq!(question.note(), None);

    let mut old = serde_json::to_value(&question).unwrap();
    old.as_object_mut().unwrap().remove("forced_arguments");
    let old: McpToolApprovalRequest = serde_json::from_value(old).unwrap();
    let factory = WorkflowFactory::new().mcp_tool_handler(StubMcp::text("ok"));
    let ran = Flow::with(factory, definition(&site, fields))
        .run(json!({}))
        .await;
    let silent = ran.requests::<McpToolApprovalRequest>().remove(0);
    for question in [old, silent] {
        assert_eq!(question.forced_arguments, None);
        assert_eq!(question.note(), Some(McpToolApprovalRequest::CAN_CHANGE));
        assert_eq!(Value::from(question.shown_arguments()), reviewed());
    }
}

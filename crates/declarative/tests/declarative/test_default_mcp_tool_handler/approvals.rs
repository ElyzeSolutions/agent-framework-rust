//! After the yes of a person exactly the arguments of the question go out.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_declarative::{McpToolApprovalRequest, ToolApprovalResponse, WorkflowFactory};
use serde_json::{Value, json};

use super::definition;
use crate::support::flow::Flow;
use crate::support::mcp::McpSite;
use crate::support::site::Reply;

fn reviewed() -> Value {
    json!({"include_drafts": true, "document_id": "doc-1"})
}

fn publish(site: &McpSite, needs_approval: bool) -> Flow {
    let fields = json!({
        "toolName": "publish",
        "arguments": reviewed(),
        "requireApproval": needs_approval,
        "output": {"result": "Local.Result", "autoSend": false},
    });
    let factory = WorkflowFactory::new().mcp_tool_handler(site.handler());
    Flow::with(factory, definition(site, fields))
}

/// Asks, changes the server, and answers in a new process.
async fn approve(site: &McpSite, approved: bool, before: impl FnOnce()) {
    let first = publish(site, true);
    let ran = first.run(json!({})).await;
    let question = ran.requests::<McpToolApprovalRequest>().remove(0);
    assert_eq!(Value::Object(question.arguments), reviewed());
    before();
    let answer = if approved {
        ToolApprovalResponse::approve()
    } else {
        ToolApprovalResponse::reject()
    };
    let next = publish(site, true).workflow;
    first
        .restored(next, |_| {}, &question.request_id, answer)
        .await;
}

fn all_declared() -> Value {
    json!({"include_drafts": {"type": "boolean"}, "document_id": {"type": "string"}})
}

fn without_drafts() -> Value {
    json!({"document_id": {"type": "string"}})
}

#[tokio::test]
async fn test_approval_resume_sends_reviewed_arguments() {
    for changes in [false, true] {
        for approved in [true, false] {
            let site = McpSite::start().await;
            *site.declared.lock().unwrap() = all_declared();
            let change = || {
                if changes {
                    *site.declared.lock().unwrap() = without_drafts();
                }
            };
            approve(&site, approved, change).await;
            let expected = if approved { vec![reviewed()] } else { vec![] };
            assert_eq!(site.arguments(), expected);
        }
    }
}

/// The first call ends the session, and the new list has one argument less.
#[tokio::test]
async fn test_approved_arguments_survive_reconnect_rediscovery() {
    let is_lost = AtomicBool::new(false);
    let declared: Arc<Mutex<Option<Arc<Mutex<Value>>>>> = Arc::default();
    let place = Arc::clone(&declared);
    let site = McpSite::with(move |body| {
        let is_first = body["method"] == "tools/call" && !is_lost.swap(true, Ordering::SeqCst);
        if body["method"] != "tools/call" {
            return None;
        }
        is_first.then(|| {
            let declared = place.lock().unwrap();
            *declared.as_ref().unwrap().lock().unwrap() = without_drafts();
            Some(Reply::new(
                404,
                &[("content-type", "text/plain")],
                "expired",
            ))
        })
    })
    .await;
    *site.declared.lock().unwrap() = all_declared();
    *declared.lock().unwrap() = Some(Arc::clone(&site.declared));
    approve(&site, true, || {}).await;
    assert_eq!(*site.declared.lock().unwrap(), without_drafts());
    // The first one is the call that the server refused.
    assert_eq!(site.arguments(), [reviewed(), reviewed()]);
    assert_eq!(site.calls().iter().sum::<usize>(), 1);
}

#[tokio::test]
async fn test_unapproved_invocation_keeps_schema_filtering() {
    let site = McpSite::start().await;
    *site.declared.lock().unwrap() = without_drafts();
    publish(&site, false).run(json!({})).await;
    assert_eq!(site.arguments(), [json!({"document_id": "doc-1"})]);
}

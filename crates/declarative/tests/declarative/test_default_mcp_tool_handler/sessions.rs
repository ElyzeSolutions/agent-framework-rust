use std::sync::atomic::Ordering;

use agent_framework_core::types::Content;
use agent_framework_declarative::{
    McpToolApprovalRequest, McpToolHandler as _, McpToolInvocation, McpToolResult,
    ToolApprovalResponse, WorkflowFactory,
};
use agent_framework_testkit::in_time;
use agent_framework_workflows::Workflow;
use futures_util::StreamExt as _;
use futures_util::future::join;
use serde_json::json;

use super::{MODES, definition, in_mode, remember};
use crate::support::flow::Flow;
use crate::support::http::pairs;
use crate::support::mcp::{McpSite, result};

fn text(result: &McpToolResult) -> &str {
    assert_eq!(result.error, None);
    result.outputs[0].as_text().unwrap()
}

#[tokio::test]
async fn test_invocations_own_separate_clients() {
    for mode in MODES {
        for at_once in [false, true] {
            let site = McpSite::start().await;
            let (handler, calls) = in_mode(&site, mode);
            let call = remember(&site.url());
            let (one, two) = (handler.invoke_tool(call.clone()), handler.invoke_tool(call));
            if at_once {
                let (one, two) = in_time(join(one, two)).await;
                assert!(one.unwrap().error.is_none() && two.unwrap().error.is_none());
            } else {
                assert_eq!(text(&in_time(one).await.unwrap()), "1");
                assert_eq!(text(&in_time(two).await.unwrap()), "1");
            }
            assert_eq!(site.sent("initialize").len(), 2);
            let expected = if mode == "none" { 0 } else { 2 };
            assert_eq!(calls.load(Ordering::SeqCst), expected);
        }
    }
}

#[tokio::test]
async fn test_real_protocol_sessions_are_terminated_before_return() {
    for mode in MODES {
        let site = McpSite::start().await;
        let (handler, _) = in_mode(&site, mode);
        let mut call = remember(&site.url());
        call.headers = pairs(&[("X-Test", "same-config")]);
        let both = join(
            handler.invoke_tool(call.clone()),
            handler.invoke_tool(call.clone()),
        );
        let (one, two) = in_time(both).await;
        assert_eq!((text(&one.unwrap()), text(&two.unwrap())), ("1", "1"));
        assert_eq!((site.calls(), site.open_sessions()), (vec![1, 1], 0));
        call.tool_name = "tools/list".to_owned();
        text(&in_time(handler.invoke_tool(call)).await.unwrap());
        assert_eq!((site.calls(), site.open_sessions()), (vec![0, 1, 1], 0));
        let got = site.site.got();
        assert!(
            got.iter()
                .all(|got| got.header("x-test") == Some("same-config"))
        );
    }
}

#[tokio::test]
async fn test_shared_handler_isolates_independent_workflows() {
    for streams in [false, true] {
        let site = McpSite::start().await;
        let factory = WorkflowFactory::new().mcp_tool_handler(site.handler());
        let make = || Flow::with(factory.clone(), definition(&site, json!({}))).workflow;
        let (one, two) = (make(), make());
        if streams {
            let read = |workflow: Workflow| async move {
                let run = workflow.run(json!({}));
                let mut stream = run.stream();
                while let Some(event) = stream.next().await {
                    event.unwrap();
                }
            };
            in_time(join(read(one), read(two))).await;
        } else {
            let run = |workflow: Workflow| async move { workflow.run(json!({})).await };
            let (one, two) = in_time(join(run(one), run(two))).await;
            assert!(one.is_ok() && two.is_ok());
        }
        assert_eq!((site.calls(), site.open_sessions()), (vec![1, 1], 0));
    }
}

#[tokio::test]
async fn test_approval_checkpoint_resume_uses_fresh_protocol_session() {
    let site = McpSite::start().await;
    let factory = WorkflowFactory::new().mcp_tool_handler(site.handler());
    let mut definition = definition(&site, json!({}));
    let mut second = definition["actions"][0].clone();
    second["id"] = "after_pause".into();
    second["requireApproval"] = true.into();
    definition["actions"].as_array_mut().unwrap().push(second);
    let make = || Flow::with(factory.clone(), definition.clone());
    let first = make();
    let ran = first.run(json!({})).await;
    assert_eq!((site.calls(), site.open_sessions()), (vec![1], 0));
    let id = ran
        .requests::<McpToolApprovalRequest>()
        .remove(0)
        .request_id;
    let yes = ToolApprovalResponse::approve();
    first.restored(make().workflow, |_| {}, &id, yes).await;
    assert_eq!((site.calls(), site.open_sessions()), (vec![1, 1], 0));
}

#[tokio::test]
async fn test_result_normalisation() {
    for texts in [&["plain text"][..], &["first", "second"]] {
        let site = McpSite::with(move |body| {
            (body["method"] == "tools/call").then(|| {
                let parts = texts
                    .iter()
                    .map(|text| json!({"type": "text", "text": text}));
                Some(result(body, &json!({"content": parts.collect::<Vec<_>>()})))
            })
        })
        .await;
        let handler = site.handler();
        let result = handler.invoke_tool(remember(&site.url()));
        let outputs = in_time(result).await.unwrap().outputs;
        let outputs: Vec<_> = outputs.iter().filter_map(Content::as_text).collect();
        assert_eq!(outputs, texts);
    }
}

/// The limits have their own tests in `catalog`. Prompts are not loaded, although a server can have some.
#[tokio::test]
async fn test_constructor_passes_invocation_and_discovery_options() {
    let site = McpSite::start().await;
    let handler = site
        .handler()
        .max_discovery_pages(12)
        .max_discovery_items(345);
    let call = McpToolInvocation {
        server_label: Some("label".to_owned()),
        headers: pairs(&[("X-Test", "value")]),
        ..remember(&site.url())
    };
    in_time(handler.invoke_tool(call)).await.unwrap();
    assert_eq!(site.sent("prompts/list").len(), 0);
    assert_eq!(site.sent("tools/list").len(), 1);
    let got = site.site.got();
    assert!(got.iter().all(|got| got.header("x-test") == Some("value")));
    let shown = format!("{handler:?}");
    assert!(shown.contains("12") && shown.contains("345"), "{shown}");
}

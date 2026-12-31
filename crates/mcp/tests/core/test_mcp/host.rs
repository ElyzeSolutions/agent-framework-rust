//! What the program gets of a result beside the text for the model.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ToolContext, ToolError, Values};
use agent_framework_mcp::{HOST_PAYLOAD, McpServer, McpServerBuilder, ServerCommand};
use serde_json::{Value, json};

use super::{failure, tools};
use crate::support::fake::{FakeServer, tool};
use crate::support::record::Recorder;
use crate::support::{object, run_with, text};

/// The outcome of a tool that a run calls.
struct Outcome {
    result: Result<Vec<Content>, ToolError>,
    properties: JsonMap,
}

impl Outcome {
    fn items(&self) -> &[Content] {
        self.result.as_ref().unwrap()
    }

    fn payload(&self) -> &Value {
        &self.properties[HOST_PAYLOAD]
    }
}

type Change = fn(McpServerBuilder) -> McpServerBuilder;

fn unchanged(builder: McpServerBuilder) -> McpServerBuilder {
    builder
}

fn server(result: &Value, change: impl FnOnce(McpServerBuilder) -> McpServerBuilder) -> McpServer {
    let result = result.clone();
    let fake = FakeServer::new().with_tools([tool("widget")]);
    let fake = fake.on("tools/call", move |_| Ok(result.clone()));
    change(fake.builder()).build().unwrap()
}

async fn call(
    result: &Value,
    change: impl FnOnce(McpServerBuilder) -> McpServerBuilder,
) -> Outcome {
    let server = server(result, change);
    let context = ToolContext::default();
    let properties = context.result_properties.clone();
    let list = tools(&server).await;
    let result = run_with(&list[0], json!({}), context).await;
    let properties = properties.take();
    Outcome { result, properties }
}

fn failing(builder: McpServerBuilder) -> McpServerBuilder {
    builder.parse_result(|_| Err(Error::new(ErrorKind::Other, "parser failed")))
}

fn fixed(text: &'static str) -> impl Fn(&JsonMap) -> Result<Vec<Content>> {
    move |_| Ok(vec![Content::text(text)])
}

fn widget() -> Value {
    json!({
        "content": [{"type": "text", "text": "Server summary"}],
        "structuredContent": {"image_url": "https://example.test/widget.png"},
        "_meta": {"source": "server"},
    })
}

#[tokio::test]
async fn test_generated_mcp_tool_preserves_complete_host_payload_once() {
    let file = json!({
        "container_id": "cntr_123",
        "container_file_citations": r#"[{"file_id":"cfile_123","filename":"result.txt"}]"#,
    });
    let result = json!({
        "_meta": {"widget": "image"},
        "content": [{"type": "text", "text": "Summary", "_meta": file}],
        "structuredContent": {"image_url": "https://example.test/widget.png"},
        "isError": false,
        "resultType": "complete",
    });
    let outcome = call(&result, unchanged).await;
    let items = outcome.items();
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].additional_properties["_meta"],
        json!({"widget": "image"})
    );
    assert!(!items[0].additional_properties.contains_key(HOST_PAYLOAD));
    assert_eq!(*outcome.payload(), result);

    let mut stored = Content::function_result("call", items.to_vec());
    stored.additional_properties = outcome.properties.clone();
    let json = serde_json::to_value(&stored).unwrap();
    let restored: Content = serde_json::from_value(json).unwrap();
    assert_eq!(restored.additional_properties[HOST_PAYLOAD], result);
    assert_eq!(restored.as_function_result(), stored.as_function_result());
}

#[tokio::test]
async fn test_generated_mcp_host_payload_replaces_duplicate_private_markers() {
    let result = json!({"content": [{"type": "text", "text": "current"}]});
    let change: Change = |builder| {
        builder.parse_result(|_| {
            let stale = |text: &str| {
                Content::text(text).with_property(HOST_PAYLOAD, json!({"stale": true}))
            };
            Ok(vec![stale("one"), stale("two")])
        })
    };
    let outcome = call(&result, change).await;
    assert_eq!(outcome.payload()["content"], result["content"]);
    assert_eq!(outcome.items().len(), 2);
    for item in outcome.items() {
        assert!(!item.additional_properties.contains_key(HOST_PAYLOAD));
    }
}

#[tokio::test]
async fn test_custom_mcp_result_parser_preserves_direct_shape_and_generated_host_payload() {
    let change: Change = |builder| builder.parse_result(fixed("Custom model summary"));
    let server = server(&widget(), change);
    let direct = server
        .call_tool("widget", JsonMap::new(), &Values::new())
        .await;
    assert_eq!(text(&direct.unwrap()), "Custom model summary");

    let outcome = call(&widget(), change).await;
    assert_eq!(text(outcome.items()), "Custom model summary");
    assert!(
        !outcome.items()[0]
            .additional_properties
            .contains_key("_meta")
    );
    assert_eq!(outcome.properties["_meta"], json!({"source": "server"}));
    assert_eq!(
        outcome.payload()["structuredContent"],
        widget()["structuredContent"]
    );
}

#[tokio::test]
async fn test_oversized_mcp_host_payload_is_omitted_without_changing_model_result() {
    let result = json!({
        "content": [{"type": "text", "text": "Server summary"}],
        "structuredContent": {"widget_data": "x".repeat(1024)},
        "_meta": {"source": "oversized"},
    });
    let (recorder, _guard) = Recorder::start();
    let change: Change = |builder| {
        let builder = builder.parse_result(fixed("Bounded model summary"));
        builder.max_host_payload_bytes(128)
    };
    let outcome = call(&result, change).await;
    assert_eq!(text(outcome.items()), "Bounded model summary");
    assert_eq!(
        outcome.properties,
        object(json!({"_meta": {"source": "oversized"}}))
    );
    let warnings = recorder.warnings();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("too large"), "{warnings:?}");
}

#[test]
fn test_mcp_host_payload_size_limit_must_be_positive_or_none() {
    let builder = || FakeServer::new().builder();
    let error = builder().max_host_payload_bytes(0).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("positive or None"));
    assert!(builder().max_host_payload_bytes(None).build().is_ok());
}

#[test]
fn test_mcp_request_timeout_must_be_positive_or_none() {
    let command = || McpServer::stdio("invalid", ServerCommand::new("test-command"));
    for builder in [FakeServer::new().builder(), command()] {
        let error = builder.request_timeout(Duration::ZERO).build().unwrap_err();
        assert_eq!(error.message(), "request_timeout must be positive or None.");
    }
    assert!(command().request_timeout(None).build().is_ok());
}

#[tokio::test]
async fn test_mcp_host_payload_size_boundary_uri_serialization_and_early_abort() {
    let results = [
        json!({
            "content": [{"type": "text", "text": "Escaped \"\n\u{2603}\" text"}],
            "structuredContent": {"widget_data": "x".repeat(1024)},
        }),
        json!({"content": [{"type": "resource_link", "uri": "file:///abc", "name": "resource"}]}),
    ];
    for result in results {
        let size = result.to_string().len();
        for (limit, is_kept) in [(size, true), (size - 1, false)] {
            let answer = result.clone();
            let fake = FakeServer::new().with_tools([tool("widget")]);
            let fake = fake.on("tools/call", move |_| Ok(answer.clone()));
            let server = fake
                .builder()
                .max_host_payload_bytes(limit)
                .build()
                .unwrap();
            let context = ToolContext::default();
            let properties = context.result_properties.clone();
            run_with(&tools(&server).await[0], json!({}), context)
                .await
                .unwrap();
            let kept = properties.take().remove(HOST_PAYLOAD);
            assert_eq!(kept, is_kept.then(|| result.clone()));
        }
    }
}

#[tokio::test]
async fn test_generated_mcp_error_preserves_complete_host_payload_on_function_result() {
    let result = json!({
        "content": [{"type": "text", "text": "Widget failed"}],
        "structuredContent": {"reason": "invalid input"},
        "isError": true,
        "_meta": {"source": "server"},
    });
    let outcome = call(&result, unchanged).await;
    assert!(matches!(outcome.result, Err(ToolError::Failed(_))));
    assert_eq!(outcome.properties["_meta"], json!({"source": "server"}));
    assert_eq!(*outcome.payload(), result);
}

#[tokio::test]
async fn test_generated_mcp_parser_failure_preserves_complete_host_payload_on_function_result() {
    let outcome = call(&widget(), failing).await;
    assert!(matches!(outcome.result, Err(ToolError::Failed(_))));
    assert_eq!(outcome.properties["_meta"], json!({"source": "server"}));
    assert_eq!(
        outcome.payload()["structuredContent"],
        widget()["structuredContent"]
    );
}

#[tokio::test]
async fn test_direct_mcp_calls_do_not_materialize_host_payload() {
    let fake = FakeServer::new().with_tools([tool("widget")]);
    let failed = json!({"content": [{"type": "text", "text": "failed"}], "isError": true});
    fake.next(
        "tools/call",
        Ok(json!({"content": [{"type": "text", "text": "ok"}]})),
    );
    fake.next("tools/call", Ok(failed));
    let server = fake.builder().max_host_payload_bytes(1).build().unwrap();
    // With this limit each payload would write a warning.
    let (recorder, _guard) = Recorder::start();
    let values = Values::new();
    let direct = || server.call_tool("widget", JsonMap::new(), &values);
    let contents = direct().await.unwrap();
    assert_eq!(text(&contents), "ok");
    assert!(contents[0].additional_properties.is_empty());
    assert_eq!(failure(direct().await), "failed");
    assert!(recorder.warnings().is_empty());
}

#[tokio::test]
async fn test_direct_mcp_parser_failure_does_not_materialize_host_payload() {
    let (recorder, _guard) = Recorder::start();
    let change: Change = |builder| failing(builder).max_host_payload_bytes(1);
    let server = server(&widget(), change);
    let error = server
        .call_tool("widget", JsonMap::new(), &Values::new())
        .await
        .unwrap_err();
    assert_eq!(error.message(), "parser failed");
    assert!(recorder.warnings().is_empty());
}

#[tokio::test]
async fn test_empty_custom_parser_projection_remains_empty() {
    let outcome = call(&widget(), |builder| {
        builder.parse_result(|_| Ok(Vec::new()))
    })
    .await;
    assert!(outcome.items().is_empty());
    assert_eq!(
        outcome.payload()["structuredContent"],
        widget()["structuredContent"]
    );
}

#[tokio::test]
async fn test_oversized_mcp_error_preserves_independently_bounded_meta() {
    let result = json!({
        "content": [{"type": "text", "text": "failed"}],
        "structuredContent": {"large": "x".repeat(1024)},
        "isError": true,
        "_meta": {"source": "small"},
    });
    let outcome = call(&result, |builder| builder.max_host_payload_bytes(128)).await;
    assert!(outcome.result.is_err());
    assert_eq!(
        outcome.properties,
        object(json!({"_meta": {"source": "small"}}))
    );
}

#[tokio::test]
async fn test_mcp_result_meta_has_independent_boundary_and_early_abort() {
    // The whole result is larger than its `_meta`, so only the `_meta` can be inside of the limit.
    let meta = json!({"source": "server", "uri": "https://example.test/resource"});
    let size = meta.to_string().len();
    let result = json!({"content": [{"type": "text", "text": "ok"}], "_meta": meta});
    let outcome = call(&result, move |builder| builder.max_host_payload_bytes(size)).await;
    assert_eq!(outcome.properties, object(json!({"_meta": meta})));
    let outcome = call(&result, move |builder| {
        builder.max_host_payload_bytes(size - 1)
    })
    .await;
    assert_eq!(outcome.properties, JsonMap::new());
}

#[tokio::test]
async fn test_oversized_mcp_meta_is_omitted_from_host_and_model_items() {
    let result = json!({
        "content": [{"type": "text", "text": "ok"}],
        "_meta": {"large": "x".repeat(1024)},
    });
    let outcome = call(&result, |builder| builder.max_host_payload_bytes(128)).await;
    assert_eq!(text(outcome.items()), "ok");
    assert_eq!(outcome.properties, JsonMap::new());
    assert!(outcome.items()[0].additional_properties.is_empty());
}

#[tokio::test]
async fn test_exhausted_aggregate_budget_rejects_meta_before_copy() {
    let result = json!({
        "content": [{"type": "text", "text": "ok"}],
        "_meta": {"small": "x"},
    });
    let server = server(&result, |builder| {
        let builder = builder.parse_result(fixed("model projection"));
        // The first call uses all of it.
        builder.max_host_payload_bytes(result.to_string().len() + r#"{"small":"x"}"#.len())
    });
    let list = tools(&server).await;
    let call = |run: &Arc<str>| {
        let context = ToolContext {
            run_id: Arc::clone(run),
            ..ToolContext::default()
        };
        let properties = context.result_properties.clone();
        let result = run_with(&list[0], json!({}), context);
        async move {
            assert_eq!(text(&result.await.unwrap()), "model projection");
            properties.take()
        }
    };
    let run: Arc<str> = "run".into();
    assert_eq!(call(&run).await.len(), 2);
    assert_eq!(call(&run).await, JsonMap::new());
    // Another run starts new, also when its id is the same text.
    assert_eq!(call(&"run".into()).await.len(), 2);
}

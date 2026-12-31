//! What the tests of Python do not say about the span of a tool.

use std::num::NonZeroU32;
use std::time::Duration;

use agent_framework_core::telemetry::metrics::TOOL_DURATION;
use agent_framework_core::telemetry::names;
use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Tool, ToolContext, ToolError, Values};
use agent_framework_testkit::{Recorder, Recording};
use serde_json::json;

fn context(recording: &Recording, switches: &[(&str, &str)]) -> ToolContext {
    ToolContext {
        values: Values::new().with(recording.telemetry(switches).unwrap()),
        ..ToolContext::default()
    }
}

fn tool<F, B, O>(run: F) -> Tool
where
    F: Fn(JsonMap, ToolContext) -> B + Send + Sync + 'static,
    B: Future<Output = O> + Send + 'static,
    O: agent_framework_core::IntoToolOutput + 'static,
{
    Tool::with_schema("work", "", json!({"type": "object"}), run)
}

#[tokio::test]
async fn without_telemetry_nothing_is_told() {
    let recording = Recorder::start();
    let context = context(&recording, &[("ENABLE_INSTRUMENTATION", "false")]);
    let tool = tool(|_, _| async { "done" });
    tool.invoke(JsonMap::new(), context).await.unwrap();
    assert!(recording.spans().is_empty());
    assert!(recording.lines().is_empty());
    assert!(recording.measured(&TOOL_DURATION).is_empty());
}

#[tokio::test]
async fn a_dropped_tool_ends_its_span_and_is_measured() {
    let recording = Recorder::start();
    let context = context(&recording, &[]);
    let tool = tool(|_, _| std::future::pending::<String>());
    let call = tool.invoke(JsonMap::new(), context);
    let ended = tokio::time::timeout(Duration::from_millis(5), call).await;
    assert!(ended.is_err());
    let span = recording.span("execute_tool");
    assert!(span.is_closed && !span.is_error());
    let measured = recording.measured(&TOOL_DURATION);
    assert_eq!(measured.len(), 1);
    assert_eq!(measured[0].get(names::ERROR_TYPE), None);
}

#[tokio::test]
async fn work_of_the_tool_is_in_its_span() {
    let recording = Recorder::start();
    let context = context(&recording, &[]);
    let tool = tool(|_, _| {
        let early = tracing::info_span!("early");
        async move {
            drop(early);
            tokio::task::yield_now().await;
            drop(tracing::info_span!("late"));
            "done"
        }
    });
    tool.invoke(JsonMap::new(), context).await.unwrap();
    let span = recording.span("execute_tool");
    assert!(recording.span("early").is_in(&span));
    assert!(recording.span("late").is_in(&span));
}

#[tokio::test]
async fn a_tool_at_its_limit_has_a_span_with_an_error() {
    let recording = Recorder::start();
    let tool = tool(|_, _| async { "done" }).max_calls(NonZeroU32::MIN);
    let call = || tool.invoke(JsonMap::new(), context(&recording, &[]));
    call().await.unwrap();
    assert!(matches!(call().await, Err(ToolError::Refused(_))));
    let spans = recording.spans();
    assert_eq!(spans.len(), 2);
    let kind = spans[1].get(names::ERROR_TYPE);
    assert_eq!(kind.as_deref(), Some("Tool"));
}

#[tokio::test]
async fn wrong_arguments_have_no_span() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Arguments {
        _number: u32,
    }
    let recording = Recorder::start();
    let tool = Tool::new("typed", "", async |_: Arguments| "done");
    let call = tool.invoke(JsonMap::new(), context(&recording, &[]));
    assert!(matches!(call.await, Err(ToolError::InvalidArguments(_))));
    assert!(recording.spans().is_empty());
}

#[tokio::test]
async fn a_question_for_a_person_is_no_error() {
    let recording = Recorder::start();
    let tool =
        tool(|_, _| async { Err::<String, _>(ToolError::NeedsInput(vec![Content::text("Who?")])) });
    let call = tool.invoke(JsonMap::new(), context(&recording, &[]));
    assert!(call.await.is_err());
    let span = recording.span("execute_tool");
    assert!(!span.is_error());
    assert_eq!(span.get(names::ERROR_TYPE), None);
}

#[tokio::test]
async fn the_server_of_a_tool_is_named_without_its_secrets() {
    let recording = Recorder::start();
    let tool = tool(|_, _| async { "done" }).change(|spec| {
        let properties = &mut spec.additional_properties;
        properties.insert("_mcp_server_name".into(), json!("shop"));
        let address = "https://me:secret-1@example.com:8443/secret-2/mcp?code=secret-3";
        properties.insert("_mcp_server_url".into(), json!(address));
    });
    let call = tool.invoke(JsonMap::new(), context(&recording, &[]));
    call.await.unwrap();
    let span = recording.span("execute_tool");
    let get = |name| span.get(name).unwrap();
    assert_eq!(get(names::TOOL_SERVER_NAME), "shop");
    assert_eq!(get(names::URL_FULL), "https://example.com:8443");
    assert_eq!(get(names::SERVER_ADDRESS), "example.com");
    assert_eq!(span.fields[names::SERVER_PORT], json!(8443));
    assert!(!recording.everything().contains("secret"));
}

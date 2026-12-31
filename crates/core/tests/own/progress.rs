//! A tool tells how far it is.

use std::time::Duration;

use agent_framework_core::types::{
    AgentResponseUpdate, ChatResponse, ChatResponseUpdate, JsonMap, ToolProgress,
};
use agent_framework_core::{Progress, Tool, ToolContext};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

/// Tells about 1,000 steps and never waits.
fn months() -> Tool {
    let run = async |_: JsonMap, context: ToolContext| {
        for step in 1..=1_000 {
            context.progress.report(json!({"read": step, "of": 1_000}));
        }
        "done"
    };
    Tool::with_schema("months", "Reads months.", json!({"type": "object"}), run)
}

#[tokio::test]
async fn a_tool_does_not_wait_for_a_slow_reader_and_the_last_value_arrives() {
    let context = ToolContext::default();
    let mut reader = context.progress.reader();
    // The tool has no point where it waits, so it ends at the first poll, before anybody reads.
    let tool = months();
    let output = tool.invoke(JsonMap::new(), context).now_or_never();
    assert!(output.unwrap().is_ok());
    let last = Duration::from_secs(5);
    let read = tokio::time::timeout(last, async { (reader.next().await, reader.next().await) });
    let value = json!({"read": 1_000, "of": 1_000});
    assert_eq!(read.await.unwrap(), (Some(value), None));
}

#[tokio::test]
async fn a_tool_can_tell_its_progress_without_a_reader() {
    let tool = months();
    let output = tool.invoke(JsonMap::new(), ToolContext::default()).await;
    assert!(output.is_ok());
    let progress = Progress::default();
    let mut reader = progress.reader();
    assert_eq!(reader.next().now_or_never(), None, "nothing is there yet");
    progress.clone().report("half");
    assert_eq!(reader.next().now_or_never(), Some(Some(json!("half"))));
}

#[test]
fn the_reader_of_a_run_gets_the_id_of_the_call_and_the_answer_keeps_nothing() {
    let progress = ToolProgress::new("af_1", "call_1", json!({"read": 4, "of": 12}));
    let update = ChatResponseUpdate {
        progress: Some(progress.clone()),
        ..ChatResponseUpdate::default()
    };
    let for_reader = AgentResponseUpdate::from(update.clone());
    assert_eq!(for_reader.progress, Some(progress));
    let line = serde_json::to_value(for_reader).unwrap();
    assert_eq!(line["progress"]["call_id"], "call_1");
    let text = ChatResponseUpdate::text_part("Hello");
    let line = serde_json::to_value(&text).unwrap();
    assert_eq!(line.get("progress"), None::<&Value>);

    let answer = ChatResponse::from_updates([update.clone(), text.clone(), update]).unwrap();
    assert_eq!(answer, ChatResponse::from_updates([text]).unwrap());
}

#[tokio::test]
async fn a_closed_progress_gives_its_last_value_and_then_nothing() {
    let progress = Progress::default();
    progress.report("before the reader");
    let mut reader = progress.reader();
    progress.report("last");
    progress.close();
    progress.report("too late");
    assert_eq!(reader.next().await, Some(json!("last")));
    assert_eq!(reader.next().await, None);
}

/// A context of a tool can be in a log. What the tool says can be private.
#[test]
fn debug_shows_no_value() {
    let context = ToolContext::default();
    let reader = context.progress.reader();
    context.progress.report("SECRET");
    let text = format!("{context:?} {reader:?}");
    assert!(!text.contains("SECRET"), "{text}");
}

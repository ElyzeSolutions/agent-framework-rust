//! `test_execution_limits.py`: the end of a run in a real virtual machine. Python runs two of these tests also with JavaScript in the sandbox.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Json, Tool};
use agent_framework_hyperlight::HyperlightOptions;
use agent_framework_testkit::in_time;
use serde_json::json;
use tokio::time::timeout;

use crate::common::real::sandboxes;
use crate::common::{
    TOO_LONG, details, eventually, execute, provider, texts, with_time, with_tools,
};
use crate::helpers::start;

/// A tool without arguments.
fn action(name: &str, run: impl Fn() -> bool + Send + Sync + 'static) -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema(name, "", schema, move |_: JsonMap, _| {
        std::future::ready(Json(run()))
    })
}

#[tokio::test]
async fn test_cancellation_stops_guest_before_reuse() {
    let (entered, completed) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let begin = Instant::now();
    let (first, last) = (Arc::clone(&entered), Arc::clone(&completed));
    let tools = vec![
        action("started", move || !first.swap(true, Ordering::SeqCst)),
        action("keep_running", move || {
            begin.elapsed() < Duration::from_secs(15)
        }),
        action("finished", move || !last.swap(true, Ordering::SeqCst)),
    ];
    let mut options = with_tools(tools);
    options.limits.max_tool_calls = u32::MAX;
    let sandboxes = sandboxes();
    let tool = provider(&sandboxes, options).tool();
    assert_eq!(texts(&execute(&tool, "print('ready')").await), ["ready\n"]);
    let code =
        "call_tool('started')\nwhile call_tool('keep_running'):\n    pass\ncall_tool('finished')";
    let run = start(&tool, code);
    eventually(|| entered.load(Ordering::SeqCst)).await;
    let stopped = Instant::now();
    run.abort();
    assert!(run.await.unwrap_err().is_cancelled());
    let recovered = execute(&tool, "print('recovered')").await;
    assert_eq!(texts(&recovered), ["recovered\n"]);
    assert!(stopped.elapsed() < Duration::from_secs(3));
    assert!(!completed.load(Ordering::SeqCst));
    // It is the same virtual machine.
    assert_eq!(sandboxes.ready(), 1);
}

#[tokio::test]
async fn test_configured_timeout_interrupts_cpu_work_and_allows_reuse() {
    let sandboxes = sandboxes();
    let warm = provider(&sandboxes, HyperlightOptions::default()).tool();
    let limited = provider(&sandboxes, with_time(100, HyperlightOptions::default())).tool();
    assert_eq!(texts(&execute(&warm, "print('ready')").await), ["ready\n"]);
    let start = Instant::now();
    let result = execute(
        &limited,
        "for value in range(100_000_000):\n    value * value",
    )
    .await;
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(details(&result), Some(TOO_LONG));
    let recovered = execute(&warm, "print('recovered')").await;
    assert_eq!(texts(&recovered), ["recovered\n"]);
}

#[tokio::test]
async fn test_default_timeout_stops_guest_before_reuse() {
    let begin = Instant::now();
    let keep = action("keep_running", move || {
        begin.elapsed() < Duration::from_secs(45)
    });
    let mut options = with_tools(vec![keep]);
    // This test is about the time.
    options.limits.max_tool_calls = u32::MAX;
    let tool = provider(&sandboxes(), options).tool();
    assert_eq!(
        texts(&in_time(execute(&tool, "print('ready')")).await),
        ["ready\n"]
    );
    let code = "while call_tool('keep_running'):\n    pass\nprint('finished')";
    // The usual limit is 30 seconds.
    let arguments = JsonMap::from_iter([("code".to_owned(), code.into())]);
    let run = tool.invoke(arguments, agent_framework_core::ToolContext::default());
    let result = timeout(Duration::from_secs(35), run)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(details(&result), Some(TOO_LONG));
    let recovered = execute(&tool, "print('recovered')").await;
    assert_eq!(texts(&recovered), ["recovered\n"]);
}

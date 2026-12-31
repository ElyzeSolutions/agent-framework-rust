//! Calls that the server runs as a task. The clock stands still, so the time between two polls costs nothing.

mod questions;

use std::time::Duration;

use agent_framework_core::types::{Content, Error};
use agent_framework_core::{Tool, Values};
use agent_framework_mcp::{McpError, McpServerBuilder, TaskOptions};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::kit::{INTERNAL, code, settle, soon};
use crate::support::fake::{FakeServer, text_result, tool};
use crate::support::{object, run, text};

/// The state of the only task.
fn state(status: &str) -> Value {
    json!({"resultType": "complete", "taskId": "task-1", "status": status, "pollIntervalMs": 1000})
}

fn with(mut json: Value, key: &str, value: Value) -> Value {
    json[key] = value;
    json
}

fn completed(result: Value) -> Value {
    with(state("completed"), "result", result)
}

/// The answer to `tools/call` that says that there is a task now.
fn created() -> Value {
    with(state("working"), "resultType", json!("task"))
}

/// A server whose only tool runs as a task that never ends by itself.
fn server() -> FakeServer {
    FakeServer::new()
        .with_tools([tool("task-tool")])
        .on("tools/call", |_| Ok(created()))
        .on("tasks/get", |_| Ok(state("working")))
        .on("tasks/update", |_| Ok(json!({"resultType": "complete"})))
        .on("tasks/cancel", |_| Ok(json!({"resultType": "complete"})))
}

async fn call(builder: McpServerBuilder) -> Result<Vec<Content>, Error> {
    let server = builder.build().unwrap();
    let (arguments, values) = (object(json!({})), Values::new());
    let work = server.call_tool("task-tool", arguments, &values);
    let limit = Duration::from_hours(1);
    let result = tokio::time::timeout(limit, work).await;
    // A request that nobody waits for runs now.
    settle().await;
    result.expect("the call does not end")
}

async fn call_well(fake: &FakeServer) -> String {
    text(&call(fake.builder()).await.unwrap())
}

/// The error of the call, and that the task was cancelled this many times.
async fn fails(fake: &FakeServer, builder: McpServerBuilder, cancels: usize) -> Error {
    let error = call(builder).await.unwrap_err();
    assert_eq!(fake.count("tasks/cancel"), cancels);
    for seen in fake.seen("tasks/cancel") {
        assert_eq!(seen.params["taskId"], "task-1");
    }
    error
}

#[tokio::test(start_paused = true)]
async fn invoke_async_task_backed_tool_returns_result_async() {
    let fake = server();
    fake.next("tasks/get", Ok(state("working")));
    fake.next("tasks/get", Ok(completed(text_result("task-result"))));
    assert_eq!(call_well(&fake).await, "task-result");
    let polls = fake.seen("tasks/get").into_iter();
    let ids: Vec<_> = polls.map(|seen| seen.params["taskId"].clone()).collect();
    assert_eq!(ids, ["task-1", "task-1"]);
    let calls = (fake.count("tools/call"), fake.count("tasks/cancel"));
    assert_eq!(calls, (1, 0));
}

#[tokio::test(start_paused = true)]
async fn invoke_async_invalid_initial_poll_interval_cancels_remote_task_async() {
    for millis in [0, -1, 4_294_967_295_i64] {
        let wrong = with(created(), "pollIntervalMs", json!(millis));
        let fake = server()
            .on("tools/call", move |_| Ok(wrong.clone()))
            .on("tasks/get", |_| Ok(json!({"status": "working"})));
        let error = fails(&fake, fake.builder(), 1).await;
        let expected = format!("pollIntervalMs of {millis}.");
        assert!(error.message().contains(&expected), "{error}");
    }
}

#[tokio::test(start_paused = true)]
async fn invoke_async_invalid_updated_poll_interval_cancels_remote_task_async() {
    let fake = server().on("tasks/get", |_| {
        Ok(with(state("working"), "pollIntervalMs", json!(0)))
    });
    let error = fails(&fake, fake.builder(), 1).await;
    assert!(error.message().contains("pollIntervalMs of 0."), "{error}");
}

/// Polls three times and gives the time that it took.
async fn polls(interval: Option<u64>, options: TaskOptions) -> Duration {
    let of = move |mut state: Value| {
        state.as_object_mut().unwrap().remove("pollIntervalMs");
        if let Some(millis) = interval {
            state["pollIntervalMs"] = json!(millis);
        }
        state
    };
    let fake = server()
        .on("tools/call", move |_| Ok(of(created())))
        .on("tasks/get", move |_| {
            Ok(of(completed(text_result("completed"))))
        });
    fake.next("tasks/get", Ok(of(state("working"))));
    fake.next("tasks/get", Ok(of(state("working"))));
    let start = Instant::now();
    let result = call(fake.builder().tasks(options)).await.unwrap();
    assert_eq!(text(&result), "completed");
    assert_eq!(fake.count("tasks/get"), 3);
    start.elapsed()
}

#[tokio::test(start_paused = true)]
async fn invoke_async_configured_polling_range_accepts_short_server_interval_async() {
    let options = TaskOptions {
        min_interval: Duration::from_millis(1),
        max_interval: Duration::from_secs(1),
        ..TaskOptions::default()
    };
    let time = polls(Some(1), options).await;
    assert!(time < Duration::from_millis(10), "{time:?}");
}

#[tokio::test(start_paused = true)]
async fn invoke_async_missing_poll_interval_constrains_fallback_to_configured_range_async() {
    let options = TaskOptions {
        max_interval: Duration::from_millis(100),
        ..TaskOptions::default()
    };
    let time = polls(None, options).await;
    let expected = Duration::from_millis(200)..Duration::from_millis(210);
    assert!(expected.contains(&time), "{time:?}");
}

#[tokio::test]
async fn invoke_async_server_without_tasks_returns_inline_result_async() {
    let fake = server().on("tools/call", |_| Ok(text_result("inline-result")));
    assert_eq!(call_well(&fake).await, "inline-result");
    assert_eq!(fake.count("tasks/get"), 0);
}

#[tokio::test(start_paused = true)]
async fn invoke_async_forwards_null_primitive_and_complex_arguments_async() {
    let fake = server().on("tasks/get", |_| Ok(completed(text_result("ok"))));
    let schema = json!({
        "type": "object",
        "properties": {"optional": {}, "count": {}, "payload": {}, "alreadyJson": {}},
    });
    fake.set_tools([crate::support::fake::tool_with("task-tool", schema)]);
    let tools = fake.server().tools(&Values::new(), None).await.unwrap();
    let arguments = json!({
        "optional": null,
        "count": 3,
        "payload": {"label": "nested"},
        "alreadyJson": [1.20e+2, null, {"caseSensitive": true}],
    });
    run(&tools[0], arguments.clone()).await.unwrap();
    assert_eq!(fake.last("tools/call")["arguments"], arguments);
}

#[tokio::test(start_paused = true)]
async fn invoke_async_simple_result_matches_mcp_client_tool_projection_async() {
    let direct = server().on("tools/call", |_| Ok(text_result("projected-result")));
    let direct = call(direct.builder().tasks(None)).await.unwrap();
    let fake = server().on("tasks/get", |_| {
        Ok(completed(text_result("projected-result")))
    });
    assert_eq!(call(fake.builder()).await.unwrap(), direct);
}

#[tokio::test(start_paused = true)]
async fn invoke_async_multiple_content_blocks_preserves_order_and_application_metadata_async() {
    for has_report in [false, true] {
        let mut facts = json!({"io.modelcontextprotocol/serverInfo": {"name": "test-server"}});
        if has_report {
            facts["example.com/report"] = json!({"revision": 2});
        }
        let result = json!({
            "_meta": facts,
            "content": [{"type": "text", "text": "summary"}, {"type": "text", "text": "details"}],
        });
        let fake = server().on("tasks/get", move |_| Ok(completed(result.clone())));
        let contents = call(fake.builder()).await.unwrap();
        assert_eq!(text(&contents), "summary\ndetails");
        // The program sees the facts beside the texts, and the model does not get them.
        for content in &contents {
            let found = &content.additional_properties["_meta"];
            let revision = &found["example.com/report"]["revision"];
            assert_eq!(revision == 2, has_report, "{found}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn invoke_async_failed_task_throws_mcp_exception_async() {
    let failure = json!({"code": INTERNAL, "message": "simulated failure"});
    let fake = server();
    fake.next("tasks/get", Ok(state("working")));
    let failed = with(state("failed"), "error", failure);
    fake.next("tasks/get", Ok(failed));
    let error = fails(&fake, fake.builder(), 0).await;
    assert!(error.message().contains("simulated failure"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn invoke_async_server_cancelled_task_throws_operation_canceled_async() {
    let fake = server();
    fake.next("tasks/get", Ok(state("working")));
    fake.next("tasks/get", Ok(state("cancelled")));
    let error = fails(&fake, fake.builder(), 0).await;
    assert!(
        error.message().contains("cancelled by the server"),
        "{error}"
    );
}

#[tokio::test(start_paused = true)]
async fn invoke_async_get_task_failure_cancels_remote_task_and_preserves_protocol_exception_async()
{
    let fake = server().on("tasks/get", |_| {
        Err(McpError::rpc(INTERNAL, "An error occurred."))
    });
    let error = fails(&fake, fake.builder(), 1).await;
    assert_eq!(code(&error), Some(INTERNAL));
    assert!(error.message().contains("An error occurred."), "{error}");
}

#[tokio::test(start_paused = true)]
async fn invoke_async_malformed_completed_result_does_not_cancel_terminal_task_async() {
    let fake = server().on("tasks/get", |_| Ok(completed(json!("malformed"))));
    fails(&fake, fake.builder(), 0).await;
}

/// Starts a call and waits for the first poll.
async fn started(fake: &FakeServer, options: TaskOptions) -> JoinHandle<()> {
    let server = fake.builder().tasks(options).build().unwrap();
    let tools = server.tools(&Values::new(), None).await.unwrap();
    let tool: Tool = tools[0].clone();
    let work = tokio::spawn(async move {
        let result = run(&tool, json!({})).await;
        panic!("it must not end: {result:?}");
    });
    soon(async {
        while fake.count("tasks/get") == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    work
}

#[tokio::test]
async fn invoke_async_local_cancellation_cancels_remote_task_async() {
    let fake = server();
    let work = started(&fake, TaskOptions::default()).await;
    work.abort();
    assert!(work.await.unwrap_err().is_cancelled());
    settle().await;
    assert_eq!(fake.count("tasks/cancel"), 1);
    assert_eq!(fake.last("tasks/cancel")["taskId"], "task-1");
}

#[tokio::test]
async fn invoke_async_local_cancellation_does_not_cancel_remote_task_when_disabled_async() {
    let fake = server();
    let options = TaskOptions {
        cancel_on_stop: false,
        ..TaskOptions::default()
    };
    let work = started(&fake, options).await;
    work.abort();
    assert!(work.await.unwrap_err().is_cancelled());
    settle().await;
    assert_eq!(fake.count("tasks/cancel"), 0);
}

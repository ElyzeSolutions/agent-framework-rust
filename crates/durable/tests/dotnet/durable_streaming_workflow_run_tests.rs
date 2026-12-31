//! The handle of a run: how far it is, what it shows, and how it ends.

use std::time::Duration;

use agent_framework_core::types::ErrorKind;
use agent_framework_durable::backend::{RunFailure, RunPhase, RunState};
use agent_framework_durable::client::Polling;
use agent_framework_durable::{RunNews, WorkflowClient, WorkflowHandle};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{DataType, DataValue, WorkflowData, WorkflowEvent};
use futures_util::{StreamExt as _, TryStreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bench::{Board, open, state};

const ID: &str = "instance-1";

fn handle(board: &Board) -> WorkflowHandle {
    let client = WorkflowClient::new(board.clone(), "orders").unwrap();
    let client = client.with_polling(Polling::every(Duration::from_millis(1), 3));
    client.attach(ID)
}

fn halted(executor: &str) -> Value {
    json!({"iteration": 0, "event": {"type": "halted", "executor_id": executor}})
}

fn running(status: Value) -> RunState {
    state(ID, RunPhase::Running, status)
}

/// A run that has these events and is at its end with one text.
fn completed(output: &str, events: &[Value]) -> RunState {
    let mut state = state(ID, RunPhase::Completed, json!({"events": events}));
    state.output = Some(json!([{"type": "string", "value": output}]));
    state
}

/// A short text for each news.
async fn news(states: impl IntoIterator<Item = RunState>) -> Vec<String> {
    let board = Board::showing(states);
    let news = handle(&board).watch().try_collect::<Vec<_>>();
    let news = in_time(news).await.unwrap();
    news.iter().map(short).collect()
}

fn short(news: &RunNews) -> String {
    let text = |data: &DataValue| data.get::<String>().unwrap();
    match news {
        RunNews::Event(one) => match &one.event {
            WorkflowEvent::Halted { executor_id } => format!("halted {executor_id}"),
            WorkflowEvent::Output { executor_id, data } => {
                format!("output {executor_id}: {}", text(data))
            }
            WorkflowEvent::Warning { message, .. } => message.clone(),
            other => panic!("not a part of these tests: {other:?}"),
        },
        RunNews::Request(request) => format!("asks {}", request.request_id),
        RunNews::Completed(outputs) => {
            let outputs: Vec<String> = outputs.iter().map(text).collect();
            format!("completed {}", outputs.join(","))
        }
        RunNews::Failed(error) => format!("failed {error}"),
        other => panic!("not a part of these tests: {other:?}"),
    }
}

#[test]
fn constructor_sets_run_id_and_workflow_name() {
    let run = handle(&Board::default());
    assert_eq!((run.id(), run.workflow()), (ID, "orders"));
}

#[tokio::test]
async fn get_status_async_maps_runtime_status_correctly_async() {
    for phase in [
        RunPhase::Pending,
        RunPhase::Running,
        RunPhase::Completed,
        RunPhase::Failed,
        RunPhase::Terminated,
        RunPhase::Suspended,
    ] {
        let run = handle(&Board::showing([state(ID, phase, json!({}))]));
        assert_eq!(run.phase().await.unwrap(), Some(phase));
    }
}

#[tokio::test]
async fn get_status_async_instance_not_found_returns_not_found_async() {
    assert_eq!(handle(&Board::default()).phase().await.unwrap(), None);
}

#[tokio::test]
async fn watch_stream_async_instance_not_found_yields_no_events_async() {
    let run = handle(&Board::default());
    let news = in_time(run.watch().collect::<Vec<_>>()).await;
    // Nothing comes from the run. An error says why, so that a wrong id is no empty run.
    let [Err(error)] = &*news else {
        panic!("one error: {news:?}");
    };
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[tokio::test]
async fn watch_stream_async_completed_with_result_yields_completed_event_async() {
    assert_eq!(news([completed("done", &[])]).await, ["completed done"]);
}

#[tokio::test]
async fn watch_stream_async_completed_with_events_in_output_yields_events_and_completion_async() {
    let news = news([completed("result", &[halted("executor-1")])]).await;
    assert_eq!(news, ["halted executor-1", "completed result"]);
}

#[tokio::test]
async fn watch_stream_async_workflow_output_event_round_trips_correctly_async() {
    let data = json!({"type": "string", "value": "test-data"});
    let output = json!({"type": "output", "executor_id": "executor-1", "data": data});
    let output = json!({"iteration": 0, "event": output});
    let news = news([completed("done", &[output])]).await;
    assert_eq!(news, ["output executor-1: test-data", "completed done"]);
}

#[tokio::test]
async fn watch_stream_async_completed_without_wrapper_yields_failed_event_async() {
    let mut state = completed("", &[]);
    state.output = Some(json!("raw output"));
    let news = news([state]).await;
    assert_eq!(
        news,
        ["failed The output of the workflow has a wrong form."]
    );
}

#[tokio::test]
async fn watch_stream_async_failed_yields_failed_event_async() {
    let mut state = state(ID, RunPhase::Failed, json!({}));
    state.failure = Some(RunFailure {
        kind: "ErrorType".to_owned(),
        message: "Something went wrong".to_owned(),
    });
    let news = news([state]).await;
    let text = "failed Workflow 'instance-1' ended with status Failed: Something went wrong";
    assert_eq!(news, [text]);
}

#[tokio::test]
async fn watch_stream_async_failed_with_no_details_yields_default_message_async() {
    let news = news([state(ID, RunPhase::Failed, json!({}))]).await;
    let text = "failed Workflow 'instance-1' ended with status Failed: no reason";
    assert_eq!(news, [text]);
}

#[tokio::test]
async fn watch_stream_async_terminated_yields_failed_event_async() {
    let board = Board::showing([state(ID, RunPhase::Terminated, json!({}))]);
    let news = in_time(handle(&board).watch().try_collect::<Vec<_>>()).await;
    let news = news.unwrap();
    let [RunNews::Failed(error)] = &*news else {
        panic!("one end: {news:?}");
    };
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(error.to_string().contains("status Terminated"), "{error}");
}

#[tokio::test]
async fn watch_stream_async_events_in_custom_status_yields_events_before_completion_async() {
    let events = [halted("exec-1")];
    let news = news([
        running(json!({"events": events})),
        completed("final", &events),
    ]);
    assert_eq!(news.await, ["halted exec-1", "completed final"]);
}

#[tokio::test]
async fn watch_stream_async_incremental_events_yields_only_new_events_per_poll_async() {
    let all = ["executor-1", "executor-2", "executor-3"].map(halted);
    let mut states: Vec<_> = (1..=3)
        .map(|count| running(json!({"events": all[..count]})))
        .collect();
    states.push(completed("done", &all));
    let expected = [
        "halted executor-1",
        "halted executor-2",
        "halted executor-3",
        "completed done",
    ];
    assert_eq!(news(states).await, expected);
}

#[tokio::test]
async fn watch_stream_async_no_new_events_on_repoll_does_not_duplicate_async() {
    let events = [halted("executor-1")];
    let same = running(json!({"events": events}));
    let states = [
        same.clone(),
        same.clone(),
        same,
        completed("result", &events),
    ];
    let news = news(states).await;
    assert_eq!(news, ["halted executor-1", "completed result"]);
}

#[tokio::test]
async fn watch_stream_async_cancellation_ends_gracefully_async() {
    let board = Board::showing([running(json!({}))]);
    let mut news = Box::pin(handle(&board).watch());
    let wait = tokio::time::timeout(Duration::from_millis(50), news.next()).await;
    assert!(wait.is_err(), "nothing comes: {wait:?}");
    drop(news);
    // Nobody looks any more after the end of the stream.
    let looks = board.looks();
    assert!(looks >= 2, "{looks}");
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(board.looks(), looks);
}

#[tokio::test]
async fn watch_stream_async_pending_request_port_yields_waiting_for_input_event_async() {
    let request = open("ApprovalPort", "approval");
    let event = json!({"iteration": 0, "event": request});
    let status = json!({"events": [event], "pending_requests": [request]});
    let board = Board::showing([running(status), completed("approved", &[event])]);
    let news = in_time(handle(&board).watch().try_collect::<Vec<_>>()).await;
    let news = news.unwrap();
    let [RunNews::Request(asked), end] = &*news else {
        panic!("one request and one end: {news:?}");
    };
    assert_eq!(asked.request_id, "ApprovalPort");
    assert_eq!(asked.data.get::<String>().as_deref(), Some("approve?"));
    assert_eq!(short(end), "completed approved");
}

#[tokio::test]
async fn watch_stream_async_pending_request_port_does_not_duplicate_on_subsequent_polls_async() {
    let asks = running(json!({"pending_requests": [open("ApprovalPort", "approval")]}));
    let news = news([asks.clone(), asks, completed("done", &[])]).await;
    assert_eq!(news, ["asks ApprovalPort", "completed done"]);
}

#[tokio::test]
async fn send_response_async_serializes_and_raises_event_async() {
    let request = open("ApprovalPort", "approval");
    let board = Board::showing([running(json!({"pending_requests": [request]}))]);
    let run = handle(&board);
    let mut news = Box::pin(run.watch());
    let Some(Ok(RunNews::Request(request))) = in_time(news.next()).await else {
        panic!("a request");
    };
    let answer = json!({"approved": true, "comments": "Looks good"});
    run.answer(&request, &answer).await.unwrap();
    let raised = (ID.to_owned(), "ApprovalPort".to_owned(), answer);
    assert_eq!(board.raised(), [raised]);
}

#[tokio::test]
async fn wait_for_completion_async_completed_returns_result_async() {
    let board = Board::showing([completed("hello world", &[])]);
    let outputs = handle(&board).outputs().await.unwrap();
    assert_eq!(texts(&outputs), ["hello world"]);
}

#[tokio::test]
async fn wait_for_completion_async_failed_throws_task_failed_exception_async() {
    let mut state = state(ID, RunPhase::Failed, json!({}));
    state.failure = Some(RunFailure {
        kind: "Error".to_owned(),
        message: "kaboom".to_owned(),
    });
    let error = handle(&Board::showing([state])).outputs().await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Workflow);
    assert!(error.to_string().ends_with("kaboom"), "{error}");
}

#[tokio::test]
async fn wait_for_completion_async_unexpected_status_throws_async() {
    let board = Board::showing([state(ID, RunPhase::Terminated, json!({}))]);
    let error = handle(&board).outputs().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
}

fn texts(outputs: &[DataValue]) -> Vec<String> {
    let texts = outputs.iter().map(|output| output.get().unwrap());
    texts.collect()
}

/// What a run with this saved output gives.
async fn outputs(output: Option<Value>) -> agent_framework_core::types::Result<Vec<DataValue>> {
    let mut state = completed("", &[]);
    state.output = output;
    handle(&Board::showing([state])).outputs().await
}

#[tokio::test]
async fn extract_result_null_output_returns_default() {
    assert_eq!(outputs(None).await.unwrap().len(), 0);
}

#[tokio::test]
async fn extract_result_wrapped_string_result_returns_unwrapped_string() {
    let found = outputs(Some(json!([{"type": "string", "value": "hello"}])));
    assert_eq!(texts(&found.await.unwrap()), ["hello"]);
}

#[tokio::test]
async fn extract_result_unwrapped_output_throws_invalid_operation_exception() {
    let error = outputs(Some(json!("raw value"))).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Payload {
    name: String,
    value: u32,
}

impl WorkflowData for Payload {
    fn data_type() -> DataType {
        DataType::named("Payload")
    }
}

#[tokio::test]
async fn extract_result_wrapped_object_result_deserializes_correctly() {
    let payload = Payload {
        name: "test".to_owned(),
        value: 42,
    };
    let saved = serde_json::to_value([DataValue::new(payload.clone())]).unwrap();
    let found = outputs(Some(saved)).await.unwrap();
    assert_eq!(found[0].get::<Payload>(), Some(payload));
}

#[tokio::test]
async fn watch_stream_async_sliding_window_maps_absolute_indices_without_duplicates_or_gaps_async()
{
    let all: Vec<Value> = (0..6)
        .map(|one| halted(&format!("executor-{one}")))
        .collect();
    let window =
        |from: usize, to: usize| running(json!({"events": all[from..to], "events_dropped": from}));
    let mut end = completed("done", &all[4..]);
    if let Some(status) = &mut end.status {
        status["events_dropped"] = json!(4);
    }
    let news = news([window(0, 3), window(2, 5), window(4, 6), end]).await;
    let mut expected: Vec<String> = (0..6).map(|one| format!("halted executor-{one}")).collect();
    expected.push("completed done".to_owned());
    assert_eq!(news, expected);
}

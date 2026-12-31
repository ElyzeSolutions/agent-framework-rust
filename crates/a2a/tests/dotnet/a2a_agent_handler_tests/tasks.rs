//! Answers as a task.

use agent_framework_a2a::server::ExecutorContext;
use agent_framework_a2a::{AnswerItem, EventWriter, TaskPlace};
use agent_framework_core::types::{Content, Error, ErrorKind};

use super::*;
use crate::events::{context, events, results, states};
use crate::fake_agent::{Act, assistant};
use crate::remote::metadata;

#[tokio::test]
async fn execute_async_when_return_task_mode_and_return_immediately_true_streams_task_updates_async()
 {
    let agent = FakeAgent::streaming(chunks());
    let server = server(builder(&agent), Answers::Tasks);
    let items = try_send(&server, returning_immediately(true), false).await;
    let StreamResponse::Task(first) = items.unwrap().remove(0) else {
        panic!("no task");
    };
    let read = async {
        loop {
            let request = serde_json::from_value(json!({"id": first.id})).unwrap();
            let params = ServiceParams::new();
            let task = server.get_task(&params, request).await.unwrap();
            if task.status.state.is_terminal() {
                return task;
            }
            tokio::task::yield_now().await;
        }
    };
    let task = in_time(read).await;
    assert_eq!(task.status.state, TaskState::Completed);
    assert_eq!(artifacts_of(&task), [["chunk 1", "chunk 2"]]);
}

#[tokio::test]
async fn execute_async_when_return_task_mode_and_return_immediately_false_returns_completed_task_async()
 {
    let agent = FakeAgent::streaming(chunks());
    let task = task_of(builder(&agent), returning_immediately(false)).await;
    assert_eq!(task.status.state, TaskState::Completed);
    assert_eq!(artifacts_of(&task), [["chunk 1chunk 2"]]);
}

#[tokio::test]
async fn execute_async_when_aggregated_task_has_no_output_completes_without_artifact_async() {
    let agent = FakeAgent::streaming(Vec::new());
    let task = task_of(builder(&agent), returning_immediately(false)).await;
    assert_eq!(task.status.state, TaskState::Completed);
    assert_eq!(artifacts_of(&task).len(), 0);
}

#[tokio::test]
async fn execute_async_when_aggregating_task_updates_preserves_artifact_metadata_async() {
    let of_answer = json!({"responseKey": "responseValue", "both": "answer"});
    let mut last = assistant(vec![Content::text("second")]);
    last.additional_properties = serde_json::from_value(json!({"both": "message"})).unwrap();
    let messages = vec![assistant(vec![Content::text("first")]), last];
    let mut answer = AgentResponse::new(messages);
    answer.additional_properties = serde_json::from_value(of_answer).unwrap();
    let agent = FakeAgent::new(Act::Say(Box::new(answer)));
    let artifacts = task_of(builder(&agent), hello()).await.artifacts.unwrap();
    assert_eq!(artifacts[0].metadata, None);
    let expected = json!({"responseKey": "responseValue", "both": "message"});
    assert_eq!(artifacts[1].metadata, metadata(expected));
}

/// Cannot write the answer.
struct Broken(ErrorKind);

impl EventWriter for Broken {
    fn write(
        &mut self,
        _: AnswerItem<'_>,
        _: &TaskPlace,
    ) -> agent_framework_core::types::Result<Vec<StreamResponse>> {
        Err(Error::new(self.0, "Metadata serialization failed"))
    }
}

async fn broken(kind: ErrorKind) -> TaskStatus {
    let agent = FakeAgent::streaming(chunks());
    let executor = builder(&agent).events(move || Broken(kind));
    let task = task_of(executor, returning_immediately(false)).await;
    assert_eq!(artifacts_of(&task).len(), 0);
    task.status
}

#[tokio::test]
async fn execute_async_when_aggregated_task_emission_is_canceled_cancels_task_async() {
    let status = broken(ErrorKind::Cancelled).await;
    assert_eq!(status.state, TaskState::Canceled);
}

#[tokio::test]
async fn execute_async_when_aggregated_task_emission_fails_fails_task_async() {
    let status = broken(ErrorKind::Agent).await;
    assert_eq!(status.state, TaskState::Failed);
    let text = "The agent encountered an unexpected error and could not complete the request.";
    assert_eq!(status.message.unwrap().parts, [Part::text(text)]);
}

/// A server gives a message for a task that it has.
fn going_on() -> ExecutorContext {
    let context = context("Go on");
    assert!(context.stored_task.is_some());
    context
}

#[tokio::test]
async fn execute_async_on_continuation_when_complete_emits_artifact_and_completed_async() {
    let agent = FakeAgent::saying("Done!");
    let events = events(&builder(&agent).build().unwrap(), going_on()).await;
    assert_eq!(results(&events)[0].artifact.parts, [Part::text("Done!")]);
    assert_eq!(states(&events).last(), Some(&TaskState::Completed));
    // The caller has the task already.
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, StreamResponse::Task(_)))
    );
}

#[tokio::test]
async fn execute_async_on_continuation_without_history_emits_working_status_async() {
    for progress in [Some("Still working"), None] {
        let messages = progress.map(|text| assistant(vec![Content::text(text)]));
        let answer = with_token(AgentResponse::new(messages.into_iter().collect()));
        for is_streamed in [false, true] {
            let agent = FakeAgent::new(Act::Say(Box::new(answer.clone())));
            let executor = builder(&agent).stream(is_streamed).build().unwrap();
            let events = events(&executor, going_on()).await;
            assert_eq!(results(&events).len(), 0);
            let Some(StreamResponse::StatusUpdate(last)) = events.last() else {
                panic!("{events:?}");
            };
            assert_eq!(last.status.state, TaskState::Working);
            assert_eq!(last.task_id, "task-123");
            assert_eq!(last.context_id, "ctx-123");
            let told = last
                .status
                .message
                .as_ref()
                .map(|message| &message.parts[..]);
            let expected = progress.map(|text| vec![Part::text(text)]);
            assert_eq!(told, expected.as_deref());
        }
    }
}

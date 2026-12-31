//! A streamed answer as artifacts, with a mark at the last part of each.

use agent_framework_a2a::ArtifactWriter;
use agent_framework_a2a::protocol::*;
use agent_framework_core::types::{AgentResponseUpdate, Error, ErrorKind};

use crate::events::{context, events, results, states};
use crate::fake_agent::{Act, FakeAgent, part};

/// The events of a run that gives these updates and then fails or not.
async fn run(updates: Vec<AgentResponseUpdate>, error: Option<Error>) -> Vec<StreamResponse> {
    let agent = FakeAgent::new(Act::Stream(updates, error));
    let executor = super::builder(&agent).stream(true);
    let executor = executor.events(|| ArtifactWriter::new().with_last_marks());
    let context = agent_framework_a2a::server::ExecutorContext {
        stored_task: None,
        ..context("Hello")
    };
    events(&executor.build().unwrap(), context).await
}

/// The id, the text, and the two marks of a part.
type Seen = (String, String, bool, bool);

fn seen(events: &[StreamResponse]) -> Vec<Seen> {
    let read = |update: TaskArtifactUpdateEvent| {
        let texts: Vec<_> = update.artifact.parts.iter().map(Part::as_text).collect();
        assert_eq!(texts.len(), 1);
        let text = texts[0].unwrap().to_owned();
        let (append, last) = (update.append, update.last_chunk);
        (
            update.artifact.artifact_id,
            text,
            append == Some(true),
            last == Some(true),
        )
    };
    results(events).into_iter().map(read).collect()
}

fn is(id: &str, text: &str, append: bool, last: bool) -> Seen {
    (id.to_owned(), text.to_owned(), append, last)
}

#[tokio::test]
async fn execute_async_streaming_when_return_task_mode_streams_task_updates_async() {
    let mut end = part(Some("m2"), "");
    end.contents.clear();
    let updates = vec![
        part(Some("m1"), "chunk 1"),
        part(Some("m1"), "chunk 2"),
        part(Some("m2"), "chunk 3"),
        end,
    ];
    let events = run(updates, None).await;
    assert!(
        matches!(&events[0], StreamResponse::Task(task) if task.status.state == TaskState::Submitted)
    );
    let expected = [
        TaskState::Submitted,
        TaskState::Working,
        TaskState::Completed,
    ];
    assert_eq!(states(&events), expected);
    let expected = [
        is("m1", "chunk 1", false, false),
        is("m1", "chunk 2", true, true),
        is("m2", "chunk 3", false, true),
    ];
    assert_eq!(seen(&events), expected);
}

#[tokio::test]
async fn execute_async_streaming_without_message_id_continues_current_artifact_async() {
    let updates = vec![
        part(Some("m1"), "m1 chunk 1"),
        part(None, "m1 chunk 2"),
        part(Some("m2"), "m2 chunk 1"),
        part(None, "m2 chunk 2"),
    ];
    let expected = [
        is("m1", "m1 chunk 1", false, false),
        is("m1", "m1 chunk 2", true, true),
        is("m2", "m2 chunk 1", false, false),
        is("m2", "m2 chunk 2", true, true),
    ];
    assert_eq!(seen(&run(updates, None).await), expected);
}

async fn is_one_artifact(id: Option<&str>) {
    let updates = vec![part(id, "chunk 1"), part(id, "chunk 2")];
    let seen = seen(&run(updates, None).await);
    let new = seen[0].0.clone();
    assert_ne!(new, "");
    let expected = [
        is(&new, "chunk 1", false, false),
        is(&new, "chunk 2", true, true),
    ];
    assert_eq!(seen, expected);
}

#[tokio::test]
async fn execute_async_streaming_without_message_ids_streams_single_artifact_async() {
    is_one_artifact(None).await;
}

#[tokio::test]
async fn execute_async_streaming_with_empty_message_ids_streams_single_artifact_async() {
    is_one_artifact(Some("")).await;
}

#[tokio::test]
async fn execute_async_streaming_when_cancellation_requested_cancels_task_async() {
    let error = Error::new(ErrorKind::Cancelled, "stop");
    let events = run(vec![part(Some("m1"), "chunk 1")], Some(error)).await;
    let expected = [
        TaskState::Submitted,
        TaskState::Working,
        TaskState::Canceled,
    ];
    assert_eq!(states(&events), expected);
    assert_eq!(seen(&events), [is("m1", "chunk 1", false, true)]);
}

#[tokio::test]
async fn execute_async_streaming_when_agent_throws_fails_task_async() {
    let error = Error::new(ErrorKind::Agent, "Stream failed");
    let events = run(vec![part(Some("m1"), "chunk 1")], Some(error)).await;
    let expected = [TaskState::Submitted, TaskState::Working, TaskState::Failed];
    assert_eq!(states(&events), expected);
    assert_eq!(seen(&events), [is("m1", "chunk 1", false, true)]);
    let Some(StreamResponse::StatusUpdate(last)) = events.last() else {
        panic!("{events:?}");
    };
    let told = &last.status.message.as_ref().unwrap().parts;
    let text = "The agent encountered an unexpected error and could not complete the request.";
    assert_eq!(told, &[Part::text(text)]);
}

#[tokio::test]
async fn execute_async_streaming_when_message_id_changes_finalizes_previous_artifact_immediately_async()
 {
    let updates = vec![part(Some("m1"), "m1 chunk"), part(Some("m2"), "m2 chunk")];
    let error = Error::new(ErrorKind::Agent, "Stream failed");
    let expected = [
        is("m1", "m1 chunk", false, true),
        is("m2", "m2 chunk", false, true),
    ];
    assert_eq!(seen(&run(updates, Some(error)).await), expected);
}

#[tokio::test]
async fn execute_async_streaming_when_message_id_reappears_uses_distinct_artifact_id_async() {
    let updates = vec![
        part(Some("m1"), "first m1"),
        part(Some("m2"), "m2"),
        part(Some("m1"), "second m1 chunk 1"),
        part(Some("m1"), "second m1 chunk 2"),
    ];
    let seen = seen(&run(updates, None).await);
    let new = seen[2].0.clone();
    assert!(new != "m1" && new != "m2");
    let expected = [
        is("m1", "first m1", false, true),
        is("m2", "m2", false, true),
        is(&new, "second m1 chunk 1", false, false),
        is(&new, "second m1 chunk 2", true, true),
    ];
    assert_eq!(seen, expected);
}

fn empty(id: &str) -> AgentResponseUpdate {
    let mut update = part(Some(id), "");
    update.contents.clear();
    update
}

#[tokio::test]
async fn execute_async_streaming_with_no_updates_completes_task_async() {
    let events = run(Vec::new(), None).await;
    assert_eq!(seen(&events), []);
    assert_eq!(states(&events).last(), Some(&TaskState::Completed));
}

#[tokio::test]
async fn execute_async_streaming_with_only_contentless_updates_completes_task_without_artifacts_async()
 {
    let events = run(vec![empty("m1"), empty("m1")], None).await;
    assert_eq!(seen(&events), []);
    assert_eq!(states(&events).last(), Some(&TaskState::Completed));
}

#[tokio::test]
async fn execute_async_streaming_when_contentless_update_changes_message_id_finalizes_previous_artifact_async()
 {
    let updates = vec![
        part(Some("m1"), "m1 chunk"),
        empty("m2"),
        part(Some("m2"), "m2 chunk"),
    ];
    let expected = [
        is("m1", "m1 chunk", false, true),
        is("m2", "m2 chunk", false, true),
    ];
    assert_eq!(seen(&run(updates, None).await), expected);
}

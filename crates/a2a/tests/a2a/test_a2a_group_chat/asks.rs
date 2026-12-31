//! The other agent asks the caller.

use std::sync::Arc;

use agent_framework_a2a::input_request_id;
use agent_framework_a2a::protocol::{PartContent, TaskStatusUpdateEvent};
use agent_framework_core::types::{Content, ContentKind, Message};
use agent_framework_core::{AgentExt as _, Session};
use agent_framework_orchestrations::ConcurrentBuilder;
use agent_framework_workflows::{CheckpointStorage as _, InMemoryCheckpointStorage};

use super::*;
use crate::remote::status;

const NO_MESSAGE: &str = "task-input-no-message";

#[tokio::test]
async fn test_concurrent_a2a_requests_with_same_remote_task_id_remain_isolated() {
    let remotes = [(); 2].map(|()| asking("task-input", &["What is your name?"]));
    let first = agent(&remotes[0], "first-remote").await;
    let second = agent(&remotes[1], "second-remote").await;
    let agents: [Arc<dyn Agent>; 2] = [Arc::new(first), Arc::new(second)];
    let workflow = ConcurrentBuilder::new(agents).build().unwrap();
    let open = questions(start(&workflow), false).await.unwrap();
    assert_eq!(open.len(), 2);
    let of = |name: &str| {
        let mut open = open.iter();
        open.find(|one| &*one.source_executor_id == name).unwrap()
    };
    let (first, second) = (of("first-remote"), of("second-remote"));
    assert_ne!(first.request_id, second.request_id);
    let sent = || remotes.each_ref().map(|remote| remote.messages().len());
    questions(reply(&workflow, first, "Alice"), false)
        .await
        .unwrap();
    assert_eq!(sent(), [2, 1]);
    questions(reply(&workflow, second, "Bob"), false)
        .await
        .unwrap();
    assert_eq!(sent(), [2, 2]);
}

#[tokio::test]
async fn test_input_required_round_trips_through_group_chat_as_agent() {
    let remote = asking("task-input", &["What is your name?"]);
    let workflow = chat(&remote, &[], &["remote"]).await.build().unwrap();
    let agent = workflow
        .as_agent()
        .name("group-chat-agent")
        .build()
        .unwrap();
    let session = Session::new();
    let first = in_time(agent.run("Start").session(&session)).await.unwrap();
    let contents = first.messages.iter().flat_map(|one| &one.contents);
    let calls = contents.filter_map(|content| match &content.kind {
        ContentKind::FunctionCall(call) if call.name == "request_info" => Some(call),
        _ => None,
    });
    let calls: Vec<_> = calls.collect();
    assert_eq!(calls.len(), 1);
    let result = Content::function_result(&calls[0].call_id, "Alice");
    let run = agent.run(Message::tool(vec![result])).session(&session);
    let last = in_time(run).await.unwrap();
    assert_eq!(last.user_input_requests().count(), 0);
    let sent = remote.messages();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].task_id.as_deref(), Some("task-input"));
    assert_eq!(text(&sent[1]), "Alice");
}

#[tokio::test]
async fn test_message_less_input_required_pauses_and_resumes_group_chat() {
    let (remote, peer) = (asking(NO_MESSAGE, &[""]), session_backed());
    let workflow = pair(&remote, &peer).await;
    let request = question(start(&workflow), false).await;
    let expected = "Remote A2A task requires input.";
    assert_eq!(asked(&request).as_text(), Some(expected));
    assert_eq!(peer.runs(), 0);
    questions(reply(&workflow, &request, "Alice"), false)
        .await
        .unwrap();
    let sent = remote.messages();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].task_id.as_deref(), Some(NO_MESSAGE));
    assert_eq!(text(&sent[1]), "Alice");
    assert_eq!(peer.runs(), 1);
}

/// The same question comes as a change of the state and as a task. Only a stream can have both.
#[tokio::test]
async fn test_duplicate_message_less_input_events_share_one_request_per_caller_turn() {
    for is_streamed in [false, true] {
        let (remote, peer) = (Remote::default(), session_backed());
        let asks = || Item::from(task(NO_MESSAGE, CONTEXT, ASKS));
        let mut first = vec![asks()];
        if is_streamed {
            let change = TaskStatusUpdateEvent {
                task_id: NO_MESSAGE.to_owned(),
                context_id: CONTEXT.to_owned(),
                status: status(ASKS, None),
                metadata: None,
            };
            first.insert(0, change.into());
        }
        remote.answer(first);
        remote.answer(vec![asks()]);
        remote.answer(vec![finished(NO_MESSAGE)]);
        let workflow = pair(&remote, &peer).await;
        let first = question(start(&workflow), is_streamed).await;
        let second = question(reply(&workflow, &first, "First answer"), is_streamed).await;
        assert_ne!(first.request_id, second.request_id);
        assert_eq!(remote.messages().len(), 2);
        let last = reply(&workflow, &second, "Second answer");
        questions(last, is_streamed).await.unwrap();
        assert_eq!((remote.messages().len(), peer.runs()), (3, 1));
    }
}

#[tokio::test]
async fn test_repeated_input_requests_for_same_remote_task_reject_stale_responses() {
    let remote = asking("task-input", &["Question 1?", "Question 2?"]);
    let peer = session_backed();
    let workflow = pair(&remote, &peer).await;
    let first = question(start(&workflow), false).await;
    let second = question(reply(&workflow, &first, "First answer"), false).await;
    assert_ne!(first.request_id, second.request_id);
    let stale = questions(reply(&workflow, &first, "Stale first answer"), false).await;
    let error = stale.unwrap_err();
    assert!(error.message().contains("unknown request ID"), "{error}");
    assert_eq!(remote.messages().len(), 2);
    questions(reply(&workflow, &second, "Second answer"), false)
        .await
        .unwrap();
    let sent = remote.messages();
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[2].task_id.as_deref(), Some("task-input"));
    assert_eq!(text(&sent[2]), "Second answer");
    assert_eq!(peer.runs(), 1);
}

#[tokio::test]
async fn test_input_required_accepts_structured_content_response() {
    const ANSWER: &str = "https://example.com/answer.pdf";
    let remote = asking("task-input", &["What is your name?"]);
    let workflow = pair(&remote, &session_backed()).await;
    let request = question(start(&workflow), false).await;
    let file = Content::uri(ANSWER, Some("application/pdf")).unwrap();
    let run = workflow.resume().answer(request.request_id, file);
    questions(run, false).await.unwrap();
    let sent = remote.messages();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].task_id.as_deref(), Some("task-input"));
    let part = &sent[1].parts[0].content;
    assert!(
        matches!(part, PartContent::Url(url) if url == ANSWER),
        "{part:?}"
    );
}

#[tokio::test]
async fn test_input_required_pauses_group_chat_and_resumes_same_task() {
    for is_streamed in [false, true] {
        let remote = asking("task-input", &["What is your name?"]);
        let peer = session_backed();
        let workflow = pair(&remote, &peer).await;
        let request = question(start(&workflow), is_streamed).await;
        assert_ne!(request.request_id, "task-input");
        let id = input_request_id(&asked(&request)).unwrap();
        assert_eq!(id, request.request_id);
        assert_eq!(asked(&request).as_text(), Some("What is your name?"));
        assert_eq!(peer.runs(), 0);
        let run = reply(&workflow, &request, "Alice");
        questions(run, is_streamed).await.unwrap();
        let sent = remote.messages();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1].task_id.as_deref(), Some("task-input"));
        assert_eq!(text(&sent[1]), "Alice");
        assert_eq!(peer.runs(), 1);
    }
}

/// A new process loads the checkpoint. It has the question, and the remote task goes on.
#[tokio::test]
async fn test_input_required_survives_group_chat_checkpoint_restoration() {
    for is_streamed in [false, true] {
        let remote = asking("task-input", &["What is your name?"]);
        let peer = session_backed();
        let storage = Arc::new(InMemoryCheckpointStorage::new());
        let build = || async {
            let shared: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
            let speakers = &["remote", "session-backed"];
            let builder = chat(&remote, &[&peer], speakers).await;
            builder.checkpoints(shared).build().unwrap()
        };
        let request = question(start(&build().await), is_streamed).await;
        assert_ne!(request.request_id, "task-input");
        let saved = storage.latest("GroupChat").await.unwrap().unwrap();
        let open = &saved.pending_request_info_events[&request.request_id];
        assert_eq!(asked(open), asked(&request));

        let restored = build().await;
        let resume = || restored.resume().checkpoint(&saved.checkpoint_id);
        let wrong = resume().answer("unrelated-request", Content::text("peer message"));
        let error = questions(wrong, is_streamed).await.unwrap_err();
        assert!(error.message().contains("unknown request ID"), "{error}");
        assert_eq!((remote.messages().len(), peer.runs()), (1, 0));

        let run = resume().answer(&request.request_id, Content::text("Alice"));
        assert_eq!(questions(run, is_streamed).await.unwrap().len(), 0);
        let sent = remote.messages();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1].task_id.as_deref(), Some("task-input"));
        assert_eq!(text(&sent[1]), "Alice");
        assert_eq!(peer.runs(), 1);
    }
}

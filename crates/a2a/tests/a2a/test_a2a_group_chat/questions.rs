//! The other agent asks something, and the answer of the caller goes back to the same task.

use agent_framework_a2a::input_request_id;
use agent_framework_core::types::{Message as OwnMessage, Role as OwnRole};
use agent_framework_core::{AgentExt as _, Session};
use agent_framework_orchestrations::ConcurrentBuilder;

use super::*;

#[tokio::test]
async fn test_concurrent_a2a_requests_with_same_remote_task_id_remain_isolated() {
    let (first, second) = (Remote::default(), Remote::default());
    let agents = [
        named(&first, "first-remote").await,
        named(&second, "second-remote").await,
    ];
    let workflow = ConcurrentBuilder::new(agents).build().unwrap();
    for remote in [&first, &second] {
        remote.add(asks("What is your name?"));
    }
    let result = run(workflow.run("Start".to_owned()), false).await;

    let request = |source: &str| {
        let requests = result.requests().into_iter();
        let mut requests = requests.filter(|request| request.source_executor_id == source);
        let request = requests.next().unwrap();
        assert!(requests.next().is_none());
        request.request_id.clone()
    };
    let (of_first, of_second) = (request("first-remote"), request("second-remote"));
    assert_eq!(result.requests().len(), 2);
    assert_ne!(of_first, of_second);

    first.add(ends("Thanks, Alice"));
    let answer = workflow.resume().answer(of_first, "Alice".to_owned());
    run(answer, false).await;
    check_answer(&first, 2, "Alice");
    assert_eq!(second.calls().len(), 1);

    second.add(ends("Thanks, Bob"));
    let answer = workflow.resume().answer(of_second, "Bob".to_owned());
    run(answer, false).await;
    check_answer(&second, 2, "Bob");
    assert_eq!(first.calls().len(), 2);
}

#[tokio::test]
async fn test_input_required_round_trips_through_group_chat_as_agent() {
    let remote = Remote::default();
    let workflow = chat([named(&remote, "remote").await], &["remote"]);
    let workflow = workflow.build().unwrap();
    let agent = workflow.as_agent().name("group-chat-agent");
    let agent = agent.build().unwrap();
    // Only the session that got a question can answer it.
    let session = Session::new();
    remote.add(asks("What is your name?"));
    let answer = in_time(agent.run("Start").session(&session).into_future());
    let answer = answer.await.unwrap();

    let contents = answer.messages.iter().flat_map(|message| &message.contents);
    let calls = contents.filter_map(Content::as_function_call);
    let calls: Vec<_> = calls.filter(|call| call.name == "request_info").collect();
    let [call] = calls[..] else {
        panic!("not one question: {calls:?}");
    };

    remote.add(ends("Thanks, Alice"));
    let reply = Content::function_result(call.call_id.clone(), "Alice");
    let reply = OwnMessage::new(OwnRole::TOOL, vec![reply]);
    let last = in_time(agent.run(reply).session(&session).into_future());
    let last = last.await.unwrap();
    assert_eq!(last.user_input_requests().count(), 0);
    check_answer(&remote, 2, "Alice");
}

#[tokio::test]
async fn test_message_less_input_required_pauses_and_resumes_group_chat() {
    let (remote, peer) = (Remote::default(), session_backed());
    let workflow = with_peer(&remote, &peer).await.build().unwrap();
    remote.add(only_asks());
    let request = asked(&run(workflow.run("Start".to_owned()), false).await);
    assert_eq!(shown(&request), "Remote A2A task requires input.");
    assert_eq!(peer.runs(), 0);

    remote.add(ends("Thanks, Alice"));
    let answer = workflow.resume();
    run(answer.answer(request.request_id, "Alice".to_owned()), false).await;
    check_answer(&remote, 2, "Alice");
    assert_eq!(peer.runs(), 1);
}

/// Only a stream can say it two times. A whole answer is one task.
#[tokio::test]
async fn test_duplicate_message_less_input_events_share_one_request_per_caller_turn() {
    for stream in [false, true] {
        let (remote, peer) = (Remote::default(), session_backed());
        let workflow = with_peer(&remote, &peer).await.build().unwrap();
        if stream {
            remote.add(TaskStatusUpdateEvent {
                context_id: CONTEXT.to_owned(),
                ..changed(TASK, TaskState::InputRequired, None)
            });
        }
        remote.add(only_asks());
        let first = asked(&run(workflow.run("Start".to_owned()), stream).await);

        remote.add(only_asks());
        let answer = Content::text("First answer");
        let answer = workflow.resume().answer(first.request_id.clone(), answer);
        let second = asked(&run(answer, false).await);
        assert_ne!(second.request_id, first.request_id);
        check_answer(&remote, 2, "First answer");

        remote.add(ends("Complete"));
        let answer = Content::text("Second answer");
        let answer = workflow.resume().answer(second.request_id, answer);
        run(answer, false).await;
        check_answer(&remote, 3, "Second answer");
        assert_eq!(peer.runs(), 1);
    }
}

#[tokio::test]
async fn test_repeated_input_requests_for_same_remote_task_reject_stale_responses() {
    let (remote, peer) = (Remote::default(), session_backed());
    let workflow = with_peer(&remote, &peer).await.build().unwrap();
    remote.add(asks("Question 1?"));
    let first = asked(&run(workflow.run("Start".to_owned()), false).await);

    remote.add(asks("Question 2?"));
    let answer = Content::text("First answer");
    let answer = workflow.resume().answer(first.request_id.clone(), answer);
    let second = asked(&run(answer, false).await);
    assert_ne!(second.request_id, first.request_id);

    let stale = Content::text("Stale first answer");
    let stale = workflow.resume().answer(first.request_id, stale);
    let error = try_run(stale, false).await.unwrap_err();
    assert!(error.message().contains("unknown request ID"), "{error}");
    assert_eq!(remote.calls().len(), 2);

    remote.add(ends("Complete"));
    let answer = Content::text("Second answer");
    let answer = workflow.resume().answer(second.request_id, answer);
    run(answer, false).await;
    check_answer(&remote, 3, "Second answer");
    assert_eq!(peer.runs(), 1);
}

#[tokio::test]
async fn test_input_required_accepts_structured_content_response() {
    const FILE: &str = "https://example.com/answer.pdf";
    let (remote, peer) = (Remote::default(), session_backed());
    let workflow = with_peer(&remote, &peer).await.build().unwrap();
    remote.add(asks("What is your name?"));
    let request = asked(&run(workflow.run("Start".to_owned()), false).await);

    remote.add(ends("Thanks, Alice"));
    let file = Content::uri(FILE, Some("application/pdf")).unwrap();
    let answer = workflow.resume().answer(request.request_id, file);
    run(answer, false).await;
    assert_eq!(remote.calls().len(), 2);
    let message = remote.message();
    assert_eq!(message.task_id.as_deref(), Some(TASK));
    assert_eq!(message.parts[0].content, PartContent::Url(FILE.to_owned()));
}

#[tokio::test]
async fn test_input_required_pauses_group_chat_and_resumes_same_task() {
    for stream in [false, true] {
        let (remote, peer) = (Remote::default(), session_backed());
        let workflow = with_peer(&remote, &peer).await.build().unwrap();
        remote.add(asks("What is your name?"));
        let request = asked(&run(workflow.run("Start".to_owned()), stream).await);
        let question = request.data.get::<Content>().unwrap();
        assert_eq!(
            input_request_id(&question).as_ref(),
            Some(&request.request_id)
        );
        assert_ne!(request.request_id, TASK);
        assert_eq!(shown(&request), "What is your name?");
        assert_eq!(peer.runs(), 0);

        remote.add(ends("Thanks, Alice"));
        let answer = workflow.resume();
        let answer = answer.answer(request.request_id, Content::text("Alice"));
        run(answer, stream).await;
        check_answer(&remote, 2, "Alice");
        assert_eq!(peer.runs(), 1);
    }
}

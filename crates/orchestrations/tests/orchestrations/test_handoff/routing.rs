//! Who has the conversation, and when it ends.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Message, Role};
use agent_framework_orchestrations::{HandoffAgentUserRequest, HandoffBuilder};
use agent_framework_testkit::{FakeClient, Reply, answer, say};
use agent_framework_workflows::{RunState, WorkflowEvent};

use super::{
    agent, asked, call_ids, handoff, mock, model, received, sent, steps_of, user_question,
};
use crate::common::{done, outputs, pairs, streamed};
use crate::helpers::{is_idle, lines};

fn from_users(messages: &[Message]) -> usize {
    let users = messages.iter().filter(|one| one.role == Role::USER);
    users.count()
}

#[tokio::test]
async fn test_handoff() {
    let triage = mock("triage", Some("specialist"));
    let specialist = mock("specialist", Some("escalation"));
    let escalation = mock("escalation", None);
    let builder = HandoffBuilder::new([&triage, &specialist, &escalation]).start_agent(&triage);
    let builder = builder.termination_condition(|messages| from_users(messages) >= 2);
    let events = streamed(
        builder
            .build()
            .unwrap()
            .run("Need technical support".to_owned()),
    )
    .await;
    let (request, _) = user_question(&events);
    assert_eq!(&*request.source_executor_id, "escalation");
}

#[test]
fn test_handoff_builder_uses_stable_default_and_custom_name() {
    let one = mock("agent", None);
    let builder = HandoffBuilder::new([&one]).start_agent(&one);
    assert_eq!(builder.build().unwrap().name(), "Handoff");
    let custom = builder.name("custom-handoff").build().unwrap();
    assert_eq!(custom.name(), "custom-handoff");
}

#[tokio::test]
async fn test_handoff_user_response_routing() {
    for (returns, starts) in [(None, 1), (Some(true), 1), (Some(false), 2)] {
        let triage = model("triage", Some("specialist"));
        let specialist = model("specialist", None);
        let first = agent(&triage, "triage");
        let builder = HandoffBuilder::new([&first, &agent(&specialist, "specialist")]);
        let mut builder = builder.start_agent(&first);
        if let Some(returns) = returns {
            builder = builder.return_to_previous(returns);
        }
        let workflow = builder.build().unwrap();
        let events = streamed(workflow.run("Need specialist help".to_owned())).await;
        let (request, _) = user_question(&events);
        assert_eq!(&*request.source_executor_id, "specialist");
        assert_eq!((triage.calls(), specialist.calls()), (1, 1));

        let more = HandoffAgentUserRequest::create_response("Additional details");
        let events = streamed(workflow.resume().answer(request.request_id.clone(), more)).await;
        let (request, _) = user_question(&events);
        assert_eq!(&*request.source_executor_id, "specialist");
        assert_eq!((triage.calls(), specialist.calls()), (starts, 2));
        let has_it = |client: &FakeClient| {
            let last = received(client, client.calls() - 1);
            let mut users = last.iter().filter(|one| one.role == Role::USER);
            users.any(|one| one.text() == "Additional details")
        };
        assert!(has_it(&specialist));
        assert_eq!(has_it(&triage), starts == 2);
    }
}

#[tokio::test]
async fn test_resume_keeps_prior_user_context_for_same_agent() {
    let reply = || {
        Reply::decide(|request| {
            let text: String = request.messages.visible().map(Message::text).collect();
            let has_number = text.contains("2939393");
            let has_reason = text.contains("damaged");
            say(format!("number: {has_number}, reason: {has_reason}"))
        })
    };
    let client = FakeClient::new([reply(), reply(), reply()]);
    let refund = agent(&client, "refund_agent");
    let builder = HandoffBuilder::new([&refund]).start_agent(&refund);
    let workflow = builder.build().unwrap();
    let events = streamed(workflow.run("My order arrived damaged.".to_owned())).await;
    assert_eq!(user_question(&events).1, "number: false, reason: true");
    for more in ["Order 2939393", "It arrived broken and unusable."] {
        let id = workflow.open_requests()[0].request_id.clone();
        let more = HandoffAgentUserRequest::create_response(more);
        let events = streamed(workflow.resume().answer(id, more)).await;
        assert_eq!(user_question(&events).1, "number: true, reason: true");
    }
    assert_eq!(client.calls(), 3);
}

#[tokio::test]
async fn test_textless_handoff_preserves_target_context_without_synthetic_user_turn() {
    const TASK: &str = "Investigate order 1234.";
    for is_streamed in [false, true] {
        let step = |target, id| answer(vec![handoff(target, id)]);
        let source = [step("target", "source-handoff-0"), say("source complete")];
        let source = FakeClient::new(source);
        let target = FakeClient::new([step("source", "target-handoff-0")]);
        let seen: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
        let turns = Arc::clone(&seen);
        let first = agent(&source, "source");
        let builder = HandoffBuilder::new([&first, &agent(&target, "target")]).start_agent(&first);
        let builder = builder.termination_condition(move |messages| {
            let users = messages.iter().filter(|one| one.role == Role::USER);
            let users: Vec<_> = users.map(Message::text).collect();
            let is_over = users.len() >= 2;
            turns.lock().unwrap().push(users);
            is_over
        });
        let workflow = builder.build().unwrap();
        let run = workflow.run(TASK.to_owned());
        let events = if is_streamed {
            streamed(run).await
        } else {
            done(run).await.events().to_vec()
        };
        let heard = |client: &FakeClient, index: usize| {
            let lines = lines(&received(client, index));
            let short = lines
                .into_iter()
                .map(|(role, text)| format!("{role}: {text}"));
            short.collect::<Vec<_>>()
        };
        let task = format!("user: {TASK}");
        assert_eq!(heard(&source, 0), [&*task]);
        assert_eq!(heard(&source, 1), [&*task, "assistant: ", "tool: "]);
        assert_eq!(heard(&target, 0), [&*task]);
        let own = vec!["source-handoff-0".to_owned()];
        assert_eq!(call_ids(&source, 1), (own.clone(), own));
        let seen = seen.lock().unwrap();
        assert!(!seen.is_empty() && seen.iter().all(|users| *users == [TASK]));
        let expected = pairs(&[("source", "target"), ("target", "source")]);
        assert_eq!(sent(&events), expected);
        let (request, _) = user_question(&events);
        assert_eq!(&*request.source_executor_id, "source");
        assert_eq!(workflow.status(), RunState::IdleWithPendingRequests);
    }
}

#[tokio::test]
async fn test_handoff_async_termination_condition() {
    let coordinator = mock("coordinator", Some("worker"));
    let count = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&count);
    let builder = HandoffBuilder::new([&coordinator, &mock("worker", None)]);
    let builder = builder.start_agent(&coordinator);
    let builder = builder.termination_condition_future(move |messages| {
        let calls = Arc::clone(&calls);
        async move {
            tokio::task::yield_now().await;
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(from_users(&messages) >= 2)
        }
    });
    let workflow = builder.build().unwrap();
    let events = streamed(workflow.run("First user message".to_owned())).await;
    let (request, _) = user_question(&events);
    let more = HandoffAgentUserRequest::create_response("Second user message");
    let events = streamed(workflow.resume().answer(request.request_id.clone(), more)).await;
    assert!(is_idle(&events));
    assert_eq!(outputs(&events), []);
    assert!(count.load(Ordering::SeqCst) > 0);
}

#[tokio::test]
async fn test_handoff_terminates_without_request_info_when_latest_response_meets_condition() {
    let text = "Replacement request submitted. Case complete.";
    let one = agent(&FakeClient::new([say(text)]), "order_agent");
    let builder = HandoffBuilder::new([&one]).start_agent(&one);
    let builder = builder.termination_condition(|messages| {
        let mut answers = messages.iter().filter(|one| one.role == Role::ASSISTANT);
        answers.any(|one| one.text().contains("Case complete."))
    });
    let events = streamed(builder.build().unwrap().run("ship replacement".to_owned())).await;
    assert!(asked(&events).is_empty() && is_idle(&events));
    assert_eq!(outputs(&events), pairs(&[("order_agent", text)]));
}

#[tokio::test]
async fn test_handoff_replay_serializes_handoff_function_results() {
    let triage = steps_of("triage", [Some("specialist"), None]);
    let specialist = steps_of("specialist", [Some("triage")]);
    let first = agent(&triage, "triage");
    let builder = HandoffBuilder::new([&first, &agent(&specialist, "specialist")]);
    let workflow = builder.start_agent(&first).build().unwrap();
    let events = streamed(workflow.run("start".to_owned())).await;
    assert_eq!(&*user_question(&events).0.source_executor_id, "triage");
    let messages = received(&triage, 1);
    let mut contents = messages.iter().flat_map(|one| &one.contents);
    let result = contents.find_map(|one| one.as_function_result()).unwrap();
    assert_eq!(result.text(), r#"{"handoff_to":"specialist"}"#);
    let is_event = |event: &&WorkflowEvent| event.name() == "handoff_sent";
    assert_eq!(events.iter().filter(is_event).count(), 2);
}

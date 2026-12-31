//! The notes of the rounds, and what a condition says about them.

use agent_framework_core::Session;
use agent_framework_harness::looping::{AgentLoop, LoopRound};

use super::{Seen, always, asked, goes, has, looping};

#[tokio::test]
async fn test_record_feedback_callable_captures_and_injects_progress() {
    let seen = Seen::default();
    let sees = seen.clone();
    let agent_loop = AgentLoop::new(always).max_rounds(3).progress(move |round| {
        sees.add(round.progress.clone());
        Some(format!("step-{}-done", round.number))
    });
    let talk = looping(agent_loop, &[]);
    goes(&talk, "task").await;
    let expected: [&[&str]; 3] = [&[], &["step-1-done"], &["step-1-done", "step-2-done"]];
    assert_eq!(seen.all(), expected);
    assert!(has(&asked(&talk.client, 1), "step-1-done"));
    assert!(has(&asked(&talk.client, 2), "step-2-done"));
}

#[tokio::test]
async fn test_feedback_fallback_records_response_text() {
    let agent_loop = AgentLoop::new(always).max_rounds(2);
    let talk = looping(agent_loop, &["first answer", "second answer"]);
    goes(&talk, "task").await;
    assert!(has(&asked(&talk.client, 1), "- first answer"));
}

#[tokio::test]
async fn test_should_continue_feedback_flows_to_callables() {
    let seen = Seen::default();
    let sees = seen.clone();
    let agent_loop = AgentLoop::new(|round: &LoopRound| {
        (round.number < 2, Some(format!("feedback-{}", round.number)))
    })
    .progress(move |round| {
        sees.add(round.feedback.clone());
        round.feedback.as_ref().map(|text| format!("logged-{text}"))
    })
    .next_input(|round| {
        round
            .feedback
            .as_ref()
            .map(|text| format!("address: {text}"))
    });
    let talk = looping(agent_loop, &[]);
    goes(&talk, "task").await;
    let expected = ["feedback-1", "feedback-2"].map(|text| Some(text.to_owned()));
    assert_eq!(seen.all(), expected);
    assert!(has(&asked(&talk.client, 1), "address: feedback-1"));
}

#[tokio::test]
async fn test_should_continue_plain_bool_yields_no_feedback() {
    let seen = Seen::default();
    let sees = seen.clone();
    let agent_loop =
        AgentLoop::new(|round: &LoopRound| round.number < 2).next_input(move |round| {
            sees.add(round.feedback.clone());
            Some("continue")
        });
    let talk = looping(agent_loop, &[]);
    goes(&talk, "task").await;
    assert_eq!(seen.all(), [None]);
}

#[tokio::test]
async fn test_inject_progress_false_exposes_kwarg_without_injecting() {
    let seen = Seen::default();
    let sees = seen.clone();
    let agent_loop = AgentLoop::new(move |round: &LoopRound| {
        sees.add(round.progress.clone());
        round.number < 2
    })
    .hide_progress();
    let talk = looping(agent_loop, &[]);
    goes(&talk, "task").await;
    let expected: [&[&str]; 2] = [&[], &["test response - task"]];
    assert_eq!(seen.all(), expected);
    assert!(!has(&asked(&talk.client, 1), "Progress so far"));
}

/// The third request of a run with this session.
async fn notes(session: Option<Session>) -> String {
    let agent_loop = AgentLoop::new(always)
        .max_rounds(3)
        .progress(|round| Some(format!("e{}", round.number)));
    let talk = looping(agent_loop, &["a", "b"]);
    let set = |request: &mut agent_framework_core::RunRequest| request.session = session;
    let _ = talk.run_with("task", set).await.response();
    let mut asked = asked(&talk.client, 2);
    asked.retain(|text| text.starts_with("Progress so far"));
    asked.pop().unwrap()
}

#[tokio::test]
async fn test_resolve_next_message_injects_full_log_without_session() {
    assert_eq!(notes(None).await, "Progress so far:\n- e1\n- e2");
}

/// The session has the older notes already.
#[tokio::test]
async fn test_resolve_next_message_injects_latest_entry_with_session() {
    let notes = notes(Some(Session::new())).await;
    assert_eq!(notes, "Progress so far:\n- e2");
}

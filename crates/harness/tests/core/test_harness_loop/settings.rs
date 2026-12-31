//! What a loop can be told.

use agent_framework_harness::looping::{AgentLoop, Judge, LoopRound};
use agent_framework_testkit::FakeClient;

use super::{alone, always, asked, goes, has, looping};

/// A negative number does not exist here.
#[tokio::test]
async fn test_rejects_non_positive_max_iterations() {
    let refused = AgentLoop::new(always).max_rounds(0);
    let error = refused.check().unwrap_err();
    assert!(error.to_string().contains("positive integer"), "{error}");
    let talk = looping(refused, &[]);
    alone(&talk, "start").await.end.unwrap_err();
    assert_eq!(talk.client.calls(), 0);
}

#[test]
fn test_judge_mode_default_max_iterations() {
    let judged = AgentLoop::judged_by(Judge::new(FakeClient::default()));
    assert_eq!(judged.round_limit(), Some(5));
}

#[test]
fn test_judge_mode_explicit_unbounded() {
    let judged = AgentLoop::judged_by(Judge::new(FakeClient::default())).max_rounds(None);
    assert_eq!(judged.round_limit(), None);
}

#[test]
fn test_judge_mode_custom_max_iterations() {
    let judged = AgentLoop::judged_by(Judge::new(FakeClient::default())).max_rounds(3);
    assert_eq!(judged.round_limit(), Some(3));
}

#[test]
fn test_default_max_iterations_applied() {
    assert_eq!(AgentLoop::new(always).round_limit(), Some(10));
}

#[test]
fn test_explicit_none_is_unbounded() {
    assert_eq!(AgentLoop::new(always).max_rounds(None).round_limit(), None);
}

/// The settings are private, so the run shows them.
#[tokio::test]
async fn test_constructor_configures_feedback_loop() {
    let agent_loop = AgentLoop::new(always)
        .max_rounds(4)
        .progress(|round| Some(format!("note-{}", round.number)))
        .fresh_context();
    assert_eq!(agent_loop.round_limit(), Some(4));
    let talk = looping(agent_loop, &[]);
    talk.goes("task").await;
    assert_eq!(talk.client.calls(), 4);
    let last = asked(&talk.client, 3);
    assert!(has(&last, "- note-1\n- note-2\n- note-3"), "{last:?}");
    assert!(!has(&last, "test response"), "{last:?}");
}

#[tokio::test]
async fn test_constructor_sets_should_continue() {
    let agent_loop = AgentLoop::new(|round: &LoopRound| round.number < 3).max_rounds(5);
    assert_eq!(agent_loop.round_limit(), Some(5));
    let talk = looping(agent_loop, &[]);
    goes(&talk, "task").await;
    assert_eq!(talk.client.calls(), 3);
}

/// A judge that says no brings another round, and the round sees the one before it.
#[tokio::test]
async fn test_with_judge_factory_builds_judge_condition() {
    let judge = FakeClient::default();
    let judged = AgentLoop::judged_by(Judge::new(judge.clone()));
    assert_eq!(judged.round_limit(), Some(5));
    let talk = looping(judged, &["first answer"]);
    talk.goes("task").await;
    assert_eq!(judge.calls(), 4);
    assert!(asked(&talk.client, 1).contains(&"first answer".to_owned()));
}

#[tokio::test]
async fn test_with_judge_forwards_fresh_context() {
    let judge = Judge::new(FakeClient::default());
    let judged = AgentLoop::judged_by(judge).fresh_context().hide_progress();
    let talk = looping(judged, &["first answer"]);
    talk.goes("task").await;
    assert!(!asked(&talk.client, 1).contains(&"first answer".to_owned()));
}

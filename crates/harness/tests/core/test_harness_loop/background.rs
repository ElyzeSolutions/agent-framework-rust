//! The condition for background agents.

use agent_framework_core::{AgentInfo, Session};
use agent_framework_harness::looping::{
    BackgroundTasksRunning, Decision, LoopCondition as _, LoopRound,
};

use crate::background::{Desk, Gate, Worker};

/// Asks after a round of this session.
async fn decide(desk: &Desk, session: Option<&Session>) -> Decision {
    let condition = BackgroundTasksRunning::new(&desk.provider);
    let round = LoopRound::new(AgentInfo::default(), session.cloned());
    condition.decide(&round).await.unwrap()
}

/// Python believes the entry in the session. Here the task must really run.
#[tokio::test]
async fn test_background_tasks_running_helper_reflects_state() {
    let gate = Gate::default();
    let worker = Worker::new("worker").says("done").after(&gate);
    let desk = Desk::new(&[&worker]).await;
    assert!(!decide(&desk, Some(&desk.session)).await.goes_on());
    desk.start("worker", "job").await;
    assert!(decide(&desk, Some(&desk.session)).await.goes_on());
    gate.open();
    desk.ended(1).await;
    assert!(!decide(&desk, Some(&desk.session)).await.goes_on());
}

/// The provider is a part of the condition, so only the session can be missing.
#[tokio::test]
async fn test_background_tasks_running_helper_requires_session_agent_and_provider() {
    let desk = Desk::new(&[&Worker::slow("worker")]).await;
    desk.start("worker", "job").await;
    assert!(!decide(&desk, None).await.goes_on());
}

#[tokio::test]
async fn test_background_tasks_running_message_lists_running_tasks() {
    let desk = Desk::new(&[&Worker::slow("worker"), &Worker::new("quick")]).await;
    desk.start("worker", "first job").await;
    desk.start("quick", "done job").await;
    desk.start("worker", "third job").await;
    desk.wait(&[2]).await;
    let decision = decide(&desk, Some(&desk.session)).await;
    let expected = "You still have 2 background task(s) running that must finish before you can complete the work:\n\
                    - #1 (worker): first job\n- #3 (worker): third job\n\nWait for these tasks to complete, retrieve their results, and \
                    incorporate them. Only stop once every background task has finished.";
    assert_eq!(decision.input().unwrap()[0].text(), expected);
    assert_eq!(decision.feedback(), Some(expected));
}

#[tokio::test]
async fn test_background_tasks_running_message_returns_none_when_idle() {
    let desk = Desk::new(&[&Worker::new("worker")]).await;
    for session in [None, Some(&desk.session)] {
        assert_eq!(decide(&desk, session).await, Decision::stop());
    }
}

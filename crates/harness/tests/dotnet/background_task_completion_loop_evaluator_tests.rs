//! `BackgroundTaskCompletionLoopEvaluatorTests.cs`

use agent_framework_core::{AgentInfo, Session};
use agent_framework_harness::background::{BackgroundTaskInfo, BackgroundTaskStatus};
use agent_framework_harness::looping::{BackgroundTasksRunning, LoopCondition as _, LoopRound};
use serde_json::json;

use super::next_text;
use crate::background::{Desk, Worker, provider};

#[tokio::test]
async fn evaluate_async_custom_template_is_honored_async() {
    let desk = Desk::new(&[&Worker::slow("Research")]).await;
    desk.start("Research", "First task").await;
    let text = "Pending ({incomplete_task_count}):\n{incomplete_tasks}";
    let condition = BackgroundTasksRunning::new(&desk.provider).with_text(text);
    let round = LoopRound::new(AgentInfo::default(), Some(desk.session.clone()));
    let decision = condition.decide(&round).await.unwrap();
    assert!(decision.goes_on());
    let expected = "Pending (1):\n- #1 (Research): First task";
    assert_eq!(next_text(&decision).as_deref(), Some(expected));
}

#[tokio::test]
async fn get_incomplete_tasks_task_with_no_in_flight_reference_is_treated_as_lost_and_excluded_async()
 {
    let provider = provider(&[&Worker::new("Research")]);
    let session = Session::new();
    let task = BackgroundTaskInfo::new(1, "Research", "First task");
    session.set(
        "background_agents",
        json!({"next_task_id": 2, "tasks": [task]}),
    );
    assert_eq!(provider.running_tasks(&session).unwrap(), []);
    let tasks = provider.tasks(&session).unwrap();
    assert_eq!(tasks[0].status, BackgroundTaskStatus::Lost);
    let round = LoopRound::new(AgentInfo::default(), Some(session));
    let condition = BackgroundTasksRunning::new(&provider);
    let decision = condition.decide(&round);
    assert!(!decision.await.unwrap().goes_on());
}

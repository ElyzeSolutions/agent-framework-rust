//! Runs with a manager without a model.

use agent_framework_core::AgentExt as _;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Message, Role};
use agent_framework_orchestrations::{
    MAGENTIC_MANAGER_NAME, MAGENTIC_ORCHESTRATOR_EVENT, MagenticBuilder, MagenticProgressLedger,
};
use agent_framework_testkit::{ScriptedAgent, in_time};
use agent_framework_workflows::WorkflowEvent;

use super::{FakeManager, team};
use crate::common::{done, outputs, pairs, streamed};
use crate::helpers::is_idle;

fn with_agent(manager: &FakeManager) -> MagenticBuilder {
    let manager = manager.clone();
    let agent = ScriptedAgent::saying("agentA", "first draft");
    MagenticBuilder::new([agent]).manager(move || manager.clone())
}

fn last_update(events: &[WorkflowEvent]) -> AgentResponseUpdate {
    let mut updates = events.iter().filter_map(WorkflowEvent::output);
    updates.next_back().unwrap()
}

#[tokio::test]
async fn test_magentic_builder_returns_workflow_and_runs() {
    let workflow = with_agent(&FakeManager::satisfied()).build().unwrap();
    let events = streamed(workflow.run("compose summary".to_owned())).await;
    let answer = last_update(&events);
    assert_eq!(answer.text(), "FINAL");
    assert_eq!(answer.author_name.as_deref(), Some(MAGENTIC_MANAGER_NAME));
    let shown = events.iter().filter(|event| {
        matches!(event, WorkflowEvent::Custom { name, .. } if name == MAGENTIC_ORCHESTRATOR_EVENT)
    });
    assert_eq!(shown.count(), 2);
}

#[tokio::test]
async fn test_magentic_final_answer_yields_update_in_streaming() {
    let workflow = with_agent(&FakeManager::satisfied()).build().unwrap();
    let events = streamed(workflow.run("compose summary".to_owned())).await;
    let answer = last_update(&events);
    assert_eq!(answer.text(), "FINAL");
    assert_eq!(answer.author_name.as_deref(), Some(MAGENTIC_MANAGER_NAME));
}

#[tokio::test]
async fn test_magentic_final_answer_yields_response_in_non_streaming() {
    let workflow = with_agent(&FakeManager::satisfied()).build().unwrap();
    let result = done(workflow.run("compose summary".to_owned())).await;
    let answers = result.outputs::<AgentResponse>();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].text(), "FINAL");
}

#[tokio::test]
async fn test_magentic_limit_termination_yields_update_in_streaming() {
    let speak = |_, _: &_| MagenticProgressLedger::speak("agentA", "go on");
    let builder = with_agent(&FakeManager::new(speak)).max_rounds(1);
    let events = streamed(builder.build().unwrap().run("round limit test".to_owned())).await;
    let limit = "Workflow terminated due to reaching maximum round count.";
    let expected = pairs(&[("magentic_orchestrator", limit)]);
    assert_eq!(outputs(&events), expected);
    assert_eq!(last_update(&events).text(), limit);
}

#[tokio::test]
async fn test_magentic_max_round_count_below_one_is_coerced_to_one() {
    let manager = FakeManager::satisfied();
    let workflow = team(&manager).max_rounds(0).build().unwrap();
    let events = streamed(workflow.run("round coercion test".to_owned())).await;
    assert_eq!(manager.looks(), 1);
    assert_eq!(outputs(&events).len(), 1);
}

#[tokio::test]
async fn test_magentic_as_agent_does_not_accept_conversation() {
    let workflow = with_agent(&FakeManager::satisfied()).build().unwrap();
    let agent = workflow.as_agent().name("magentic-agent").build().unwrap();
    let conversation = vec![
        Message::new(Role::SYSTEM, vec!["Guidelines".into()]).with_author("system"),
        Message::user("Summarize the findings").with_author("requester"),
    ];
    let error = in_time(agent.run(conversation)).await.unwrap_err();
    let text = "Magentic only support a single task message to start the workflow.";
    assert!(error.to_string().contains(text), "{error}");
}

#[tokio::test]
async fn test_magentic_orchestrator_round_limit_produces_partial_result() {
    let workflow = team(&FakeManager::satisfied()).max_rounds(1).build();
    let events = streamed(workflow.unwrap().run("round limit test".to_owned())).await;
    assert!(is_idle(&events));
    assert_eq!(last_update(&events).role, Some(Role::ASSISTANT));
}

#[tokio::test]
async fn test_magentic_stall_and_reset_reach_limits() {
    let manager =
        FakeManager::new(|_, _| MagenticProgressLedger::speak("agentA", "done").without_progress());
    let builder = team(&manager).max_rounds(10).max_stalls(0).max_resets(1);
    let events = streamed(builder.build().unwrap().run("test limits".to_owned())).await;
    assert!(is_idle(&events));
    let limit = "Workflow terminated due to reaching maximum reset count.";
    assert_eq!(last_update(&events).text(), limit);
}

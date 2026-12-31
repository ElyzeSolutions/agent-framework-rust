//! A person looks at the plan.

use agent_framework_core::types::Message;
use agent_framework_orchestrations::{MagenticPlanReviewRequest, MagenticPlanReviewResponse};
use agent_framework_workflows::{RequestInfo, WorkflowEvent};

use super::{FakeManager, team};
use crate::common::{outputs, pairs, streamed};
use crate::helpers::is_idle;

/// The open question about a plan.
pub fn review(events: &[WorkflowEvent]) -> (RequestInfo, MagenticPlanReviewRequest) {
    let mut events = events.iter().rev();
    let found = events.find_map(|event| match event {
        WorkflowEvent::Request(request) => Some(request.clone()),
        _ => None,
    });
    let request = found.unwrap();
    let question = request.data.get().unwrap();
    (request, question)
}

#[tokio::test]
async fn test_magentic_workflow_plan_review_approval_to_completion() {
    let manager = FakeManager::satisfied();
    let workflow = team(&manager).plan_review(true).build().unwrap();
    let events = streamed(workflow.run("do work".to_owned())).await;
    let (request, question) = review(&events);
    assert_eq!(manager.looks(), 0);
    let answered = workflow.resume();
    let events = streamed(answered.answer(&*request.request_id, question.approve())).await;
    assert!(is_idle(&events));
    let expected = pairs(&[("magentic_orchestrator", "FINAL")]);
    assert_eq!(outputs(&events), expected);
}

#[tokio::test]
async fn test_magentic_plan_review_with_revise() {
    let manager = FakeManager::satisfied();
    let workflow = team(&manager).plan_review(true).build().unwrap();
    let events = streamed(workflow.run("do work".to_owned())).await;
    let (request, question) = review(&events);
    assert!(question.plan.text().contains("Do X"));
    let better = question.revise("Looks good; consider Z");
    let events = streamed(workflow.resume().answer(&*request.request_id, better)).await;
    let (request, question) = review(&events);
    assert!(question.plan.text().contains("A2") && question.plan.text().contains("Do Z"));
    assert_eq!(manager.seen.lock().unwrap().replans, 1);
    let good = MagenticPlanReviewResponse::approve();
    let events = streamed(workflow.resume().answer(&*request.request_id, good)).await;
    assert!(is_idle(&events));
    let seen = manager.seen.lock().unwrap();
    let history = seen.looks[0].chat_history.iter();
    let texts: Vec<_> = history.map(Message::text).collect();
    assert_eq!(texts[..2], ["do work", "Looks good; consider Z"]);
    assert_eq!(texts[2..], [question.plan.text()]);
}

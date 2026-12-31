//! A workflow asks something, and the screen gives an answer, a wrong one, or none.

use agent_framework_core::types::Message;
use agent_framework_workflows::{DataType, WorkflowData};
use serde::{Deserialize, Serialize};

use super::{choose, flight_app, has_booked};
use crate::support::workflow::{Open, show, starts, texts};
use crate::support::*;

/// A thread that waits for the choice of a flight.
async fn paused() -> Talk {
    let talk = Talk {
        endpoint: flight_app(),
        thread: "thread-flights",
    };
    no_error(&talk.say("Book me a flight").await);
    talk
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PlanReview {
    review: Vec<Message>,
}

impl WorkflowData for PlanReview {
    fn data_type() -> DataType {
        DataType::named("plan_review")
    }
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_resumes_dataclass_response_from_json() {
    let workflow = starts("plan_review", |ctx| async move {
        ctx.ask_with_id::<_, PlanReview>("plan-review", "ship it".to_owned());
        Ok(())
    });
    let workflow = workflow.on_answer(|_: String, answer: PlanReview, ctx: Open| async move {
        let verdict = answer.review.first().map(Message::text);
        let verdict = verdict.unwrap_or_else(|| "approved".into());
        ctx.output(format!("Plan {verdict}"));
        Ok(())
    });
    let talk = Talk::new(show(workflow), "thread-plan");
    no_error(&talk.say("Draft a plan").await);
    let payload = json!({"review": []});
    let events = talk.resume(&[answer("plan-review", &payload)]).await;
    no_error(&events);
    assert_eq!(texts(&events), "Plan approved");
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_emits_canonical_interrupt_and_resumes() {
    let talk = Talk {
        endpoint: flight_app(),
        thread: "thread-flights",
    };
    let asked = talk.ask("Book me a flight").await;
    assert_eq!(len(&asked), 1);
    let interrupt = &asked[0];
    assert_eq!(interrupt["id"], "flight-choice");
    assert_eq!(interrupt["reason"], "input_required");
    assert_eq!(interrupt["message"], "Choose a flight");
    assert_eq!(interrupt["responseSchema"]["type"], "object");
    let marks = &interrupt["metadata"]["agent_framework"];
    assert_eq!(marks["type"], "workflow_request_info");
    assert_eq!(marks["request_id"], "flight-choice");

    let events = talk.resume(&[choose("KLM")]).await;
    has_booked(&events, "KLM");
    is_over(&events);
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_cancelled_resume_completes_normally() {
    let talk = paused().await;
    let events = talk.resume(&[cancel("flight-choice")]).await;
    exactly(&events, &["RUN_STARTED", "RUN_FINISHED"]);

    let events = talk.say("Book a different flight").await;
    no_error(&events);
    assert_eq!(interrupts_in(&events)[0]["id"], "flight-choice");
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_new_input_with_pending_interrupt_emits_run_error() {
    let events = paused().await.say("I prefer KLM").await;
    assert_eq!(codes(&events), json!(["WORKFLOW_RESUME_REQUIRED"]));
    assert_eq!(texts(&events), "");
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_malformed_resume_entry_emits_run_error() {
    let entry = json!({"status": "resolved", "payload": {"airline": "KLM"}});
    let input = json!({"messages": [], "forwardedProps": {"command": {"resume": [entry]}}});
    let events = paused().await.send(&input).await;
    assert_eq!(codes(&events), json!(["WORKFLOW_RESUME_INVALID"]));
}

#[tokio::test]
async fn test_endpoint_workflow_request_info_invalid_response_payload_emits_run_error() {
    let wrong = answer("flight-choice", &json!("KLM"));
    let events = paused().await.resume(&[wrong]).await;
    assert_eq!(codes(&events), json!(["WORKFLOW_RESUME_INVALID_RESPONSE"]));
}

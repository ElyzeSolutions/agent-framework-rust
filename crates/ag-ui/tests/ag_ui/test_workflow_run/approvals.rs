//! The decision of a person about a call.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, FunctionCall};

use crate::support::workflow::{
    Open, answers, approval, decision, go, refund, resumes, run, show, starts, texts,
};
use crate::support::*;

#[tokio::test]
async fn test_workflow_run_resume_content_response_from_json_payload() {
    let workflow = show(refund());
    let decided = decision(&go(&workflow).await, true);
    let events = run(&workflow, &answers(&json!("approval-1"), &decided)).await;
    no_error(&events);
    is_over(&events);
    assert!(texts(&events).contains("approved"));
}

#[tokio::test]
async fn test_workflow_run_approval_resume_entry_approved() {
    let workflow = show(refund());
    let first_run = go(&workflow).await;
    assert_eq!(len(&interrupts_in(&first_run)), 1);
    let decided = decision(&first_run, true);
    let events = run(&workflow, &resumes("approval-1", &decided)).await;
    bookends(&events);
    no_error(&events);
    is_over(&events);
    assert!(texts(&events).contains("approved"));
}

#[tokio::test]
async fn test_workflow_run_explicit_resume_overrides_stale_message_approval() {
    let workflow = show(refund());
    let decided = decision(&go(&workflow).await, false);
    let mut input = resumes("approval-1", &decided);
    input["messages"] = json!([{
        "role": "user",
        "content": "",
        "function_approvals": [{
            "approved": true,
            "id": "approval-1",
            "call_id": "refund-call",
            "name": "submit_refund",
            "arguments": {"order_id": "12345", "amount": "$89.99"},
        }],
    }]);
    let said = texts(&run(&workflow, &input).await);
    assert!(said.contains("rejected") && !said.contains("approved"));
}

#[tokio::test]
async fn test_workflow_run_approval_argument_mismatch_emits_run_error() {
    let handled = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&handled);
    let arguments = json!({"order_id": "12345", "amount": "$89.99"});
    let question = approval("approval-1", "submit_refund", "refund-call", &arguments);
    let executor = starts("approval_executor", move |ctx| {
        ctx.ask_with_id::<_, Content>("approval-1", question.clone());
        async { Ok(()) }
    });
    let executor = executor.on_answer(move |_: Content, answer: Content, ctx: Open| {
        let call = answer
            .as_approval_response()
            .and_then(|it| it.function_call.clone());
        let call = call.and_then(|call| call.as_function_call().map(FunctionCall::arguments_map));
        seen.lock().unwrap().extend(call);
        ctx.output("handled".to_owned());
        async { Ok(()) }
    });
    let workflow = show(executor);
    let mut decided = decision(&go(&workflow).await, true);
    decided["function_call"]["arguments"] = json!({"order_id": "99999", "amount": "$1000.00"});
    let events = run(&workflow, &resumes("approval-1", &decided)).await;
    assert!(handled.lock().unwrap().is_empty());
    exactly(&events, &["RUN_STARTED", "RUN_ERROR"]);
    assert_eq!(events[1]["code"], "WORKFLOW_RESUME_INVALID_RESPONSE");
}

#[tokio::test]
async fn test_workflow_run_approval_resume_entry_denied() {
    let workflow = show(refund());
    let decided = decision(&go(&workflow).await, false);
    let events = run(&workflow, &resumes("approval-1", &decided)).await;
    bookends(&events);
    no_error(&events);
    is_over(&events);
    assert!(texts(&events).contains("rejected"));
}

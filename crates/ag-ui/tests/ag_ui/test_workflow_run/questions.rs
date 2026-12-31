//! Questions of a workflow, and answers that a person gives in different forms.

use agent_framework_core::types::{Content, Message};
use agent_framework_workflows::{DataValue, WorkflowData};

use crate::support::workflow::{
    Dict, Open, alone, answers, approval, asks, go, resumes, run, show, starts, texts,
};
use crate::support::*;
use agent_framework_ag_ui::AgUiWorkflow;

fn asks_json(id: &str, question: Value) -> AgUiWorkflow {
    asks(id, DataValue::json(question), Dict::data_type())
}

fn is_required(events: &Value) {
    exactly(events, &["RUN_STARTED", "RUN_ERROR"]);
    assert_eq!(events[1]["code"], "WORKFLOW_RESUME_REQUIRED");
}

#[tokio::test]
async fn test_workflow_run_request_info_emits_interrupt_and_resume_works() {
    let workflow = show(starts("requester", |ctx| async move {
        ctx.ask::<_, String>("Need approval".to_owned());
        Ok(())
    }));
    let first_run = go(&workflow).await;
    assert_eq!(len(&of_type(&first_run, "RUN_FINISHED")), 1);
    let interrupts = interrupts_in(&first_run);
    assert_eq!(len(&interrupts), 1);
    let id = &interrupts[0]["id"];
    assert!(is_filled(id));
    let events = run(&workflow, &answers(id, &json!("approved"))).await;
    bookends(&events);
    no_error(&events);
}

#[tokio::test]
async fn test_workflow_run_request_info_interrupt_uses_raw_dict_value() {
    let question = json!({
        "message": "Choose a flight",
        "options": [{"airline": "KLM"}],
        "recommendation": {"airline": "KLM"},
        "agent": "flights",
    });
    let events = go(&asks_json("flights-choice", question)).await;
    let interrupt = &interrupts_in(&events)[0];
    assert_eq!(interrupt["id"], "flights-choice");
    assert_eq!(interrupt["reason"], "input_required");
    assert_eq!(interrupt["message"], "Choose a flight");
    let value = &interrupt["metadata"]["agent_framework"]["value"];
    assert_eq!(value["agent"], "flights");
    assert_eq!(value["message"], "Choose a flight");
}

#[tokio::test]
async fn test_workflow_run_resume_from_forwarded_command_payload() {
    let workflow = asks_json("flights-choice", json!({"options": [{"airline": "KLM"}]}));
    go(&workflow).await;
    let answer = json!({"airline": "KLM", "departure": "AMS", "arrival": "SFO"});
    let mut input = resumes("flights-choice", &answer);
    let resume = input["resume"].take();
    let input = json!({"messages": [], "forwarded_props": {"command": {"resume": resume}}});
    let events = run(&workflow, &input).await;
    no_error(&events);
    is_over(&events);
}

#[tokio::test]
async fn test_workflow_run_structured_user_json_with_pending_request_emits_run_error() {
    let workflow = asks_json("hotel-choice", json!({"options": [{"name": "Hotel Zoe"}]}));
    go(&workflow).await;
    is_required(&run(&workflow, &user(&dumps(&json!({"name": "Hotel Zoe"})))).await);
}

#[tokio::test]
async fn test_workflow_run_resume_message_list_from_json_payload() {
    let workflow = show(
        starts("message_request_executor", |ctx| async move {
            let question = DataValue::json(json!({"prompt": "Need user follow-up"}));
            ctx.ask_value("handoff-user-input", question, Vec::<Message>::data_type());
            Ok(())
        })
        .on_answer(|_: DataValue, answer: Vec<Message>, ctx: Open| async move {
            let text = answer.first().map_or_default(Message::text);
            ctx.output(format!("Captured response: {text}"));
            Ok(())
        }),
    );
    go(&workflow).await;
    let words = said("Please ship a replacement instead.");
    let answer = json!([{"role": "user", "contents": words}]);
    let events = run(&workflow, &answers(&json!("handoff-user-input"), &answer)).await;
    no_error(&events);
    is_over(&events);
    assert!(texts(&events).contains("replacement"));
}

#[tokio::test]
async fn test_workflow_run_plain_text_follow_up_does_not_infer_interrupt_response() {
    let question = json!({
        "message": "Choose a flight",
        "options": [{"airline": "KLM"}, {"airline": "United"}],
        "agent": "flights",
    });
    let workflow = asks_json("flights-choice", question);
    go(&workflow).await;
    let asked = json!({
        "id": "flights-choice",
        "type": "function",
        "function": {"name": "request_info", "arguments": "{}"},
    });
    let input = json!({"messages": [
        {"role": "assistant", "content": "", "tool_calls": [asked]},
        {"role": "user", "content": "I prefer KLM please"},
    ]});
    is_required(&run(&workflow, &input).await);
}

#[tokio::test]
async fn test_workflow_run_empty_turn_with_pending_request_emits_run_error() {
    let workflow = asks_json("pick-one", json!({"prompt": "choose"}));
    go(&workflow).await;
    is_required(&run(&workflow, &json!({"messages": []})).await);
}

#[tokio::test]
async fn test_workflow_run_does_not_cancel_until_resolved_siblings_validate() {
    let ids = ["approval-cancelled", "approval-resolved"];
    let inner = alone(starts("writer", move |ctx| async move {
        for id in ids {
            let question = approval(
                id,
                "write_record",
                &format!("call-{id}"),
                &json!({"value": id}),
            );
            ctx.ask_with_id::<_, Content>(id, question);
        }
        Ok(())
    }));
    let workflow = AgUiWorkflow::new(inner.clone());
    let mut first_run = user_in("thread-mixed-invalid", "go");
    first_run["run_id"] = json!("run-1");
    no_error(&run(&workflow, &first_run).await);

    let input = json!({
        "runId": "run-mixed-invalid",
        "threadId": "thread-mixed-invalid",
        "messages": [],
        "resume": [
            {"interruptId": "approval-cancelled", "status": "cancelled"},
            {
                "interruptId": "approval-resolved",
                "status": "resolved",
                "payload": {"approved": true, "editedArgs": "not an object"},
            },
        ],
    });
    let events = run(&workflow, &input).await;
    exactly(&events, &["RUN_STARTED", "RUN_ERROR"]);
    assert_eq!(events[1]["code"], "WORKFLOW_RESUME_INVALID_RESPONSE");
    let mut open: Vec<_> = inner
        .open_requests()
        .into_iter()
        .map(|it| it.request_id)
        .collect();
    open.sort();
    assert_eq!(open, ids);
}

#[tokio::test]
async fn test_workflow_run_available_interrupts_logged() {
    let workflow = show(starts("noop", |_| async { Ok(()) }));
    let mut input = user("go");
    input["available_interrupts"] = json!([{"id": "req_1", "type": "request_info"}]);
    let events = run(&workflow, &input).await;
    bookends(&events);
    no_error(&events);
}

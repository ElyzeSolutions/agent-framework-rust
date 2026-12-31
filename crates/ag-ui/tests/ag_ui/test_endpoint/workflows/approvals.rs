//! A workflow asks for the approval of a call.

use agent_framework_ag_ui::AgUiWorkflow;
use agent_framework_core::types::Content;
use agent_framework_testkit::FakeClient;
use agent_framework_workflows::{AgentExecutor, ExecutorBuilder, SubWorkflow, WorkflowBuilder};

use crate::support::workflow::{Open, approval, refund, refund_with, show, starts, texts};
use crate::support::*;

fn order() -> Value {
    json!({"order_id": "12345", "amount": 89.99})
}

/// Asks for this call, and shows with which arguments it may run.
fn echoes(question: Content) -> ExecutorBuilder {
    starts("approval", move |ctx| {
        ctx.ask_with_id::<_, Content>("approval-1", question.clone());
        async { Ok(()) }
    })
    .on_answer(|_: Content, answer: Content, ctx: Open| async move {
        let answer = answer.as_approval_response().expect("a decision");
        let arguments = answer
            .function_call
            .as_deref()
            .unwrap()
            .as_function_call()
            .unwrap()
            .arguments_map();
        ctx.output(dumps(&Value::Object(arguments)));
        Ok(())
    })
}

/// Asks for the refund, and gives the person's answer. Returns the arguments that the workflow got.
async fn edited(payload: &Value) -> Value {
    let question = approval("approval-1", "submit_refund", "refund-call", &order());
    let talk = Talk::new(show(echoes(question)), "thread-approval");
    no_error(&talk.say("Refund the order").await);
    let events = talk.resume(&[answer("approval-1", payload)]).await;
    no_error(&events);
    serde_json::from_str(&texts(&events)).unwrap()
}

#[tokio::test]
async fn test_workflow_endpoint_emits_canonical_tool_approval_interrupt() {
    let talk = Talk::new(show(refund_with(&order())), "thread-approval");
    let interrupt = talk.ask("Refund the order").await[0].clone();
    assert_eq!(interrupt["id"], "approval-1");
    assert_eq!(interrupt["reason"], "tool_call");
    assert_eq!(interrupt["toolCallId"], "refund-call");
    let schema = json!({
        "type": "object",
        "properties": {
            "approved": {"type": "boolean", "description": "Whether the requested tool call is approved."},
            "accepted": {"type": "boolean", "description": "Legacy alias for approved."},
            "order_id": {"type": "string", "description": "Optional edited value for the 'order_id' tool argument."},
            "amount": {"type": "number", "description": "Optional edited value for the 'amount' tool argument."},
            "editedArgs": {
                "type": "object",
                "description": "Full replacement of the tool arguments. Not merged.",
                "properties": {"order_id": {"type": "string"}, "amount": {"type": "number"}},
                "required": ["order_id", "amount"],
                "additionalProperties": false,
            },
        },
        "anyOf": [{"required": ["approved"]}, {"required": ["accepted"]}],
        "additionalProperties": false,
    });
    // The order of the names says nothing.
    let mut found = interrupt["responseSchema"].clone();
    let names = found["properties"]["editedArgs"]["required"].as_array_mut();
    names
        .unwrap()
        .sort_by_key(|name| std::cmp::Reverse(text(name)));
    assert_eq!(found, schema);
    let marks = &interrupt["metadata"]["agent_framework"];
    assert_eq!(marks["type"], "function_approval_request");
}

#[tokio::test]
async fn test_workflow_endpoint_accepts_canonical_tool_approval_resume() {
    let talk = Talk::new(show(refund()), "thread-approval");
    no_error(&talk.say("Refund the order").await);
    let events = talk.resume(&[agree("approval-1")]).await;
    no_error(&events);
    assert_eq!(texts(&events), "Refund tool call approved.");
}

#[tokio::test]
async fn test_workflow_endpoint_applies_canonical_approval_edited_args() {
    let new = json!({"order_id": "54321", "amount": 49.5});
    let payload = json!({"approved": true, "editedArgs": new});
    assert_eq!(edited(&payload).await, new);
}

#[tokio::test]
async fn test_workflow_endpoint_accepts_legacy_partial_approval_edits() {
    let payload = json!({"accepted": true, "amount": 49.5});
    let new = json!({"order_id": "12345", "amount": 49.5});
    assert_eq!(edited(&payload).await, new);
}

#[tokio::test]
async fn test_workflow_endpoint_hosted_approval_rejects_argument_edits() {
    let label = json!({"additional_properties": {"server_label": "refund-server"}});
    let hosted = call("hosted_refund", "hosted-call", json!({"order_id": "12345"}));
    let question = content(&json!({
        "type": "function_approval_request",
        "id": "approval-1",
        "function_call": joined(&[hosted, label]),
    }));
    let talk = Talk::new(show(echoes(question)), "thread-approval");
    let interrupt = talk.ask("Refund the order").await[0].clone();
    let fields = &interrupt["responseSchema"]["properties"];
    let names: Vec<_> = fields.as_object().unwrap().keys().collect();
    assert_eq!(names.len(), 2);
    assert!(has(fields, "approved") && has(fields, "accepted"));

    let payload = json!({"approved": true, "editedArgs": {"order_id": "54321"}});
    let events = talk.resume(&[answer("approval-1", &payload)]).await;
    assert_eq!(codes(&events), json!(["WORKFLOW_RESUME_INVALID_RESPONSE"]));
}

#[tokio::test]
async fn test_workflow_endpoint_nested_mixed_approval_resume() {
    let ran = Ran::new();
    let refund = ran.guarded("submit_refund", &["order_id"], "Refunded");
    let both = json!([
        call(
            "submit_refund",
            "refund-call-1",
            json!({"order_id": "order-1"})
        ),
        call(
            "submit_refund",
            "refund-call-2",
            json!({"order_id": "order-2"})
        ),
    ]);
    let client = FakeClient::new([reply(&[both]), says("Approved sibling completed.")]);
    let agent = AgentExecutor::new(std::sync::Arc::new(chat_agent(&client, refund)));
    let child = WorkflowBuilder::new(agent.build().unwrap());
    let nested = SubWorkflow::new("nested-workflow", &child.build().unwrap());
    let nested = nested.direct_output().propagate_requests().build().unwrap();
    let parent = WorkflowBuilder::new(&nested).build().unwrap();
    let talk = Talk::new(AgUiWorkflow::new(parent), "thread-nested-mixed");

    let asked = talk.ask("Refund both orders").await;
    let id_of = |call_id: &str| {
        let found = items(&asked).find(|one| one["toolCallId"] == call_id);
        found.expect("a question about the call")["id"].clone()
    };
    assert_eq!(len(&asked), 2);
    let answers = [
        cancel(id_of("refund-call-1")),
        agree(id_of("refund-call-2")),
    ];
    let events = talk.resume(&answers).await;
    no_error(&events);
    assert_eq!(texts(&events), "Approved sibling completed.");
    assert_eq!(client.requests().len(), 2);
    assert_eq!(ran.all(), ["submit_refund:order-2"]);
}

#[tokio::test]
async fn test_workflow_endpoint_cancelled_agent_approval_does_not_block_next_approval() {
    let asks = |id: &str, call_id: &str| {
        let question = approval(id, "submit_refund", call_id, &json!({"order_id": id}));
        Stub::new(&json!([{"contents": [as_json(question)], "role": "assistant"}]))
    };
    let agent = Changing::new(asks("approval-1", "refund-call-1"));
    let executor = AgentExecutor::new(std::sync::Arc::new(agent.clone()));
    let workflow = WorkflowBuilder::new(executor.build().unwrap());
    let workflow = AgUiWorkflow::new(workflow.build().unwrap());
    let talk = Talk::new(workflow, "thread-agent-approval");

    assert_eq!(talk.ask("First refund").await[0]["id"], "approval-1");
    // The agent hears of the cancel, and it does not ask again.
    agent.set(Stub::new(&json!([])));
    no_error(&talk.resume(&[cancel("approval-1")]).await);
    agent.set(asks("approval-2", "refund-call-2"));
    assert_eq!(talk.ask("Second refund").await[0]["id"], "approval-2");
    agent.set(Stub::new(&updates(&[said("Second refund completed.")])));
    let events = talk.resume(&[agree("approval-2")]).await;
    no_error(&events);
    assert_eq!(texts(&events), "Second refund completed.");
}

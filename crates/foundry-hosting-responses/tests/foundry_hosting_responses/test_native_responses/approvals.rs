//! Questions for an approval, and the answers to them.

use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_foundry_hosting::StoreErrorKind;
use agent_framework_workflows::{Context, DataValue, Executor};
use serde_json::{Value, json};

use crate::support::flows::{Flows, approvals, decision, flow, texts};
use crate::support::{Reply, content, of_type, user};

/// Asks for the approval of a call at an MCP server, and then gives the call.
fn mcp_approval() -> Executor {
    let ask = |_: String, ctx: Context| async move {
        let call = content(json!({
            "type": "function_call", "call_id": "mcpr-provider-1", "id": "mcpr-provider-1", "name": "search",
            "arguments": {"q": "docs"}, "hosted": true, "server_name": "docs",
            "additional_properties": {"server_label": "docs"},
        }));
        let question = Content::approval_request("mcpr-provider-1", call);
        ctx.ask_with_id::<_, Content>("mcp-request", question);
        Ok(())
    };
    let decide = |question: Content, answer: Content, ctx: Context<(), DataValue>| async move {
        if !answer.as_approval_response().unwrap().approved {
            ctx.output(DataValue::new("denied".to_owned()));
            return Ok(());
        }
        let id = &question.as_approval_request().unwrap().id;
        let call = content(json!({
            "type": "mcp_server_tool_call", "call_id": "mcp-call-1", "tool_name": "search", "server_name": "docs",
            "arguments": {"q": "x"}, "additional_properties": {"approval_request_id": id},
        }));
        ctx.output(DataValue::new(AgentResponse {
            messages: vec![Message::new(Role::ASSISTANT, vec![call])],
            ..AgentResponse::default()
        }));
        Ok(())
    };
    let build = Executor::builder("mcp_approval").on(ask).on_answer(decide);
    build.build().unwrap()
}

fn decisions(reply: &Reply, answers: [bool; 2]) -> Vec<Value> {
    let ids = reply.questions();
    assert_eq!(ids.len(), 2);
    let ids = ids.iter().zip(answers);
    ids.map(|(id, approve)| decision(id, approve)).collect()
}

#[tokio::test]
async fn test_approval_wire_ids_bind_only_to_exact_pending_checkpoint() {
    let caller = Flows::new(|| flow(&approvals())).caller();
    let first = caller.say("/safe").await;
    let full = decisions(&first, [true, false]);
    let new = user(json!([{"type": "input_text", "text": "more"}]));
    let wrong = [
        (
            vec![full[0].clone()],
            "complete pending workflow request batch",
        ),
        (
            vec![full[0].clone(), full[0].clone(), full[1].clone()],
            "Duplicate workflow replies",
        ),
        (
            vec![decision("forged", true), full[1].clone()],
            "unavailable in this exact pending checkpoint",
        ),
        (
            vec![full[0].clone(), full[1].clone(), new],
            "cannot be mixed with new input",
        ),
    ];
    for (replies, text) in wrong {
        for stream in [false, true] {
            let refused = caller.follow_as(replies.clone(), &first, stream).await;
            refused.assert_wrong(text);
        }
    }
    let more = json!({"previous_response_id": first.id(), "agent_session_id": "other"});
    let other = caller.send(full.clone(), more).await;
    assert_eq!(other.answer()["status"], "failed");
    let other = caller.as_user("other").follow(full.clone(), &first).await;
    assert_eq!(other.answer()["status"], "failed");
    let done = caller.follow(full.clone(), &first).await;
    assert_eq!(texts(&done.complete()), ["first:true", "second:false"]);
    let replay = caller.follow(full, &first).await;
    assert_eq!(replay.answer()["status"], "failed");
}

#[tokio::test]
async fn test_workflow_mcp_call_carries_issued_approval_request_id() {
    for stream in [false, true] {
        let caller = Flows::new(|| flow(&mcp_approval())).caller();
        let first = caller.say("docs").await;
        let id = first.question();
        assert_ne!(id, "mcpr-provider-1");
        let answer = vec![decision(&id, true)];
        let reply = caller.follow_as(answer, &first, stream).await;
        let calls = reply.output_of("mcp_call");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["approval_request_id"], *id);
        if stream {
            for kind in ["response.output_item.added", "response.output_item.done"] {
                let items = reply.events_of(kind).into_iter();
                let items: Vec<Value> = items.map(|event| event["item"].clone()).collect();
                let calls = of_type(&items, "mcp_call");
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0]["approval_request_id"], *id);
            }
        }
        let stored = caller.stored(&reply.id()).await;
        assert_eq!(stored["output"], reply.answer()["output"]);
        assert!(!stored.to_string().contains("internal_metadata"));
    }
}

#[tokio::test]
async fn test_workflow_denied_approval_is_not_linked_to_an_mcp_call() {
    for stream in [false, true] {
        let caller = Flows::new(|| flow(&mcp_approval())).caller();
        let first = caller.say("docs").await;
        let id = first.question();
        let answer = vec![decision(&id, false)];
        let reply = caller.follow_as(answer, &first, stream).await;
        assert_eq!(texts(&reply.complete()), ["denied"]);
        assert_eq!(reply.output().len(), 1);
        assert!(!reply.body.contains("mcp_call"));
        assert!(!json!(reply.output()).to_string().contains(&id));
    }
}

#[tokio::test]
async fn test_partial_conversation_approval_batch_is_rejected_before_claiming_the_checkpoint() {
    let flows = Flows::new(|| flow(&approvals()));
    let caller = flows.caller();
    let more = json!({"conversation": "conv_partial_approvals"});
    let first = caller.send("/safe", more.clone()).await;
    let full = decisions(&first, [false, true]);
    let before = flows.states.find("").await;
    let part = json!({"conversation": "conv_partial_approvals", "stream": true});
    let partial = caller.send(vec![full[1].clone()], part).await;
    partial.assert_wrong("complete pending workflow request batch");
    assert_eq!(flows.states.find("").await, before);
    let done = caller.send(full, more).await;
    assert_eq!(texts(&done.complete()), ["first:false", "second:true"]);
}

/// Nobody can answer a question that is not saved, so nobody gets it.
#[tokio::test]
async fn test_pair_write_failure_withholds_tentative_approval_output() {
    for stream in [false, true] {
        let flows = Flows::new(|| flow(&approvals()));
        flows.states.fail_put(|_, value| {
            let asks = value["snapshot"].to_string();
            asks.contains("mcp_approval_request")
                .then_some(StoreErrorKind::Unavailable)
        });
        let reply = flows
            .caller()
            .send("/safe", json!({"stream": stream}))
            .await;
        assert_eq!(reply.answer()["status"], "failed");
        assert_eq!(reply.answer()["output"], json!([]));
        assert!(!reply.body.contains("mcp_approval_request"));
        assert!(!reply.body.contains("the store has a secret"));
    }
}

//! Questions to the caller, and their answers.

use agent_framework_core::types::{Content, Result};
use agent_framework_foundry_hosting::WorkflowTurn;
use agent_framework_workflows::DataValue;
use serde_json::{Value, json};

use super::ticket;
use crate::support::flows::{Notes, approvals, decide_all, host, reviews, ticket_turn};
use crate::support::states::States;
use crate::support::{Caller, Reply, hosted};

/// Answers are contents, as the caller got the questions.
fn content_turn(body: &Value) -> Result<WorkflowTurn> {
    let Some(replies) = body["responses"].as_object() else {
        return ticket_turn(body);
    };
    let reply = |(id, reply): (&String, &Value)| {
        let reply: Content = serde_json::from_value(reply.clone())?;
        Ok((id.clone(), DataValue::new(reply)))
    };
    let replies: Result<Vec<_>> = replies.iter().map(reply).collect();
    Ok(WorkflowTurn::replies(replies?)?.with_stream(body["stream"] == true))
}

fn assert_refused(reply: &Reply, is_stream: bool) {
    assert_eq!(reply.status, if is_stream { 200 } else { 409 });
    reply.assert_only(409, "invalid_workflow_turn");
}

#[tokio::test]
async fn test_json_approval_metadata_is_bound_to_exact_pending_calls_before_dispatch() {
    for is_stream in [false, true] {
        let (states, decisions) = (States::default(), Notes::default());
        // Each request finds a new container.
        let send = async |body: &Value| {
            let own = decisions.clone();
            let host = host(&states, move || approvals(&own), content_turn);
            Caller::local(host).send(body).await
        };
        let asked = send(&ticket("T-1", is_stream)).await.questions();
        assert_eq!(asked.len(), 2);
        let ids: Vec<&str> = asked
            .iter()
            .map(|question| question["request_id"].as_str().unwrap())
            .collect();
        let answers: Vec<Value> = asked
            .iter()
            .map(|question| {
                let request = question["data"].clone();
                let request: Content = serde_json::from_value(request).unwrap();
                let request = request.as_approval_request().unwrap();
                let call = (*request.function_call).clone();
                let answer = Content::approval_response(&*request.id, true, Some(call));
                serde_json::to_value(answer).unwrap()
            })
            .collect();
        let reply = |first: &Value, second: &Value| json!({"responses": {(ids[0]): first, (ids[1]): second}, "stream": is_stream});
        assert_refused(&send(&reply(&answers[0], &answers[0])).await, is_stream);
        assert_eq!(decisions.all().len(), 0);
        let mut forged = answers[0].clone();
        forged["function_call"]["arguments"] = json!({"ticket_id": "forged"});
        assert_refused(&send(&reply(&forged, &answers[1])).await, is_stream);
        assert_eq!(decisions.all().len(), 0);
        let good = reply(&answers[0], &answers[1]);
        assert_eq!(send(&good).await.outputs().len(), 2);
        assert_eq!(decisions.all(), ["true", "true"]);
        assert_refused(&send(&good).await, is_stream);
        assert_eq!(decisions.all().len(), 2);
    }
}

#[tokio::test]
async fn test_partial_replies_do_not_consume_authority_and_complete_replies_survive_restart() {
    for is_stream in [false, true] {
        let (states, replies) = (States::default(), Notes::default());
        let send = async |body: &Value| {
            let own = replies.clone();
            let make = move || reviews(&Notes::default(), &own);
            Caller::local(host(&states, make, ticket_turn))
                .send(body)
                .await
        };
        let asked = send(&ticket("T-1", is_stream)).await.questions();
        assert_eq!(asked.len(), 2);
        let partial = decide_all(&asked[..1], true, is_stream);
        assert_refused(&send(&partial).await, is_stream);
        assert_eq!(replies.all().len(), 0);
        let complete = decide_all(&asked, true, is_stream);
        let reply = send(&complete).await;
        assert_eq!(reply.outputs().len(), 2);
        assert_eq!(reply.questions().len(), 0);
        let mut seen = replies.all();
        seen.sort();
        assert_eq!(seen, ["security:true", "support:true"]);
        assert_refused(&send(&complete).await, is_stream);
        assert_eq!(replies.all().len(), 2);
    }
}

#[tokio::test]
async fn test_pending_reply_cannot_cross_scope_or_forge_a_request() {
    for (session, user, id) in [
        ("sandbox-b", "user-a", None),
        ("sandbox-a", "user-b", None),
        ("sandbox-a", "user-a", Some("forged")),
    ] {
        let (states, replies) = (States::default(), Notes::default());
        let caller = |session: &str, user: &str, call: &str| {
            let own = replies.clone();
            let make = move || reviews(&Notes::default(), &own);
            let host = host(&states, make, ticket_turn);
            let caller = Caller::new(host, hosted("")).with_session(session);
            caller.as_user(user, call)
        };
        let first = caller("sandbox-a", "user-a", "first");
        let mut asked = first.send(&ticket("T-1", false)).await.questions();
        if let Some(id) = id {
            asked[0]["request_id"] = id.into();
        }
        let reply = caller(session, user, "second");
        let reply = reply.send(&decide_all(&asked, true, false)).await;
        assert_refused(&reply, false);
        assert_eq!(replies.all().len(), 0);
    }
}

/// The questions of a new conversation, and a caller for its next turns.
async fn asked(replies: &Notes) -> (Caller, Vec<Value>) {
    let own = replies.clone();
    let make = move || reviews(&Notes::default(), &own);
    let caller = Caller::local(host(&States::default(), make, ticket_turn));
    let asked = caller.send(&ticket("T-1", false)).await.questions();
    (caller, asked)
}

#[tokio::test]
async fn test_new_input_does_not_discard_pending_replies() {
    let replies = Notes::default();
    let (caller, asked) = asked(&replies).await;
    assert_refused(&caller.send(&ticket("T-2", false)).await, false);
    let reply = caller.send(&decide_all(&asked, true, false)).await;
    assert_eq!(reply.outputs().len(), 2);
    assert_eq!(replies.all().len(), 2);
}

#[tokio::test]
async fn test_invalid_mixed_reply_batch_does_not_consume_valid_authority() {
    let replies = Notes::default();
    let (caller, asked) = asked(&replies).await;
    let mut mixed = asked.clone();
    mixed[1]["request_id"] = "forged".into();
    let reply = caller.send(&decide_all(&mixed, true, false)).await;
    assert_refused(&reply, false);
    assert_eq!(replies.all().len(), 0);
    let reply = caller.send(&decide_all(&asked, true, false)).await;
    assert_eq!(reply.outputs().len(), 2);
    assert_eq!(replies.all().len(), 2);
}

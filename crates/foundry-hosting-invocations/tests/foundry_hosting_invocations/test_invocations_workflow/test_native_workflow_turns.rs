//! One turn after the other.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_foundry_hosting::{
    CheckpointStores, FoundryCheckpoints, RequestContext, RequestScope,
};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    CheckpointStorage, Context, DataType, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use serde::ser::Error as _;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

use super::{call, ticket};
use crate::support::flows::{Notes, Ticket, flow, host, ticket_turn, tickets, tickets_as};
use crate::support::states::States;
use crate::support::{Caller, hosted};

/// A new container for the same user, each time.
fn counting(states: &States, calls: &Notes) -> Caller {
    let calls = calls.clone();
    Caller::local(host(states, move || tickets(&calls), ticket_turn))
}

fn turn(outputs: &[Value]) -> &Value {
    assert_eq!(outputs.len(), 1);
    &outputs[0]["turn"]
}

#[tokio::test]
async fn test_new_wrappers_from_shared_builder_fail_before_second_dispatch() {
    for is_stream in [false, true] {
        let calls = Notes::default();
        let executor = tickets_as("ticket-start", &calls);
        let make = move || flow("shared-builder", &executor);
        let caller = Caller::local(host(&States::default(), make, ticket_turn));
        let first = caller.send(&ticket("T-1", is_stream)).await;
        assert_eq!(first.outputs().len(), 1);
        let second = caller.send(&ticket("T-2", is_stream)).await;
        assert!(!second.is_stream());
        second.assert_unprepared();
        assert_eq!(calls.all(), ["T-1/none"]);
    }
}

#[tokio::test]
async fn test_typed_input_state_and_output_survive_fresh_factories_and_host_replacement() {
    for is_stream in [false, true] {
        let (states, calls) = (States::default(), Notes::default());
        for number in 1..=3 {
            let caller = call(&counting(&states, &calls), &format!("call-{number}"));
            let reply = caller
                .send(&ticket(&format!("T-{number}"), is_stream))
                .await;
            assert_eq!(reply.is_stream(), is_stream);
            let previous = (number > 1).then(|| format!("T-{}", number - 1));
            let expected = json!({
                "ticket": {"ticket_id": format!("T-{number}"), "question": "Help"},
                "turn": number,
                "previous_ticket": previous,
            });
            assert_eq!(reply.outputs(), [expected]);
            if is_stream {
                let end = reply.events().pop().unwrap();
                assert_eq!(end, crate::support::done("session"));
            }
        }
        assert_eq!(calls.all(), ["T-1/call-1", "T-2/call-2", "T-3/call-3"]);
    }
}

#[tokio::test]
async fn test_local_turn_ids_are_host_owned_when_no_call_id_exists() {
    let calls = Notes::default();
    let caller = counting(&States::default(), &calls);
    for number in 1..=2 {
        let body = json!({"ticket_id": format!("T-{number}"), "response_id": "caller-collision"});
        assert_eq!(turn(&caller.send(&body).await.outputs()), number);
    }
    assert_eq!(calls.all(), ["T-1/none", "T-2/none"]);
}

#[tokio::test]
async fn test_trusted_call_ids_not_body_ids_control_records_and_duplicate_calls_do_not_dispatch() {
    let (states, calls) = (States::default(), Notes::default());
    let own = calls.clone();
    let host = host(&states, move || tickets(&own), ticket_turn);
    let caller = Caller::hosted(host).with_session("sandbox");
    let body = json!({
        "ticket_id": "T-1",
        "response_id": "caller-collision",
        "previous_response_id": "forged-parent",
        "agent_session_id": "forged-sandbox",
        "session_id": "forged-session",
        "user_id": "forged-user",
        "call_id": "forged-call",
    });
    for (id, number) in [("trusted-1", 1), ("trusted-2", 2), ("trusted-2", 2)] {
        let reply = caller.as_user("user", id).send(&body).await;
        assert_eq!(turn(&reply.outputs()), number);
    }
    assert_eq!(calls.all(), ["T-1/trusted-1", "T-1/trusted-2"]);
}

/// A type of a program.
#[derive(Clone, Serialize, Deserialize)]
struct Due {
    ticket_id: String,
    due: String,
}

impl WorkflowData for Due {
    fn data_type() -> DataType {
        DataType::named("due")
    }
}

#[tokio::test]
async fn test_native_output_keeps_pydantic_application_json() {
    let make = || {
        let run = |ticket: Ticket, ctx: Context<(), Due>| async move {
            let due = "2026-10-01".to_owned();
            let ticket_id = ticket.ticket_id;
            ctx.output(Due { ticket_id, due });
            Ok(())
        };
        flow("model-output", &Executor::function("start", run).unwrap())
    };
    for is_stream in [false, true] {
        let caller = Caller::local(host(&States::default(), make, ticket_turn));
        let reply = caller.send(&ticket("T-1", is_stream)).await;
        let expected = json!({"ticket_id": "T-1", "due": "2026-10-01"});
        assert_eq!(reply.outputs(), [expected]);
    }
}

#[tokio::test]
async fn test_hosted_workflow_isolates_same_user_sandboxes_and_other_users() {
    for is_stream in [false, true] {
        let (states, calls) = (States::default(), Notes::default());
        for round in 1..=2 {
            for (session, user) in [("a", "user-a"), ("b", "user-a"), ("a", "user-b")] {
                let own = calls.clone();
                let host = host(&states, move || tickets(&own), ticket_turn);
                let caller = Caller::new(host, hosted("")).with_session(session);
                let caller = caller.as_user(user, &format!("call-{round}-{session}-{user}"));
                let reply = caller.send(&ticket("T", is_stream)).await;
                assert_eq!(turn(&reply.outputs()), round);
            }
        }
    }
}

type Storages = Arc<Mutex<Vec<Arc<dyn CheckpointStorage>>>>;

/// Remembers the places of the checkpoints.
#[derive(Clone)]
struct Recording {
    inner: FoundryCheckpoints,
    storages: Storages,
}

impl CheckpointStores for Recording {
    fn for_request(
        &self,
        scope: Option<&RequestScope>,
        id: &str,
        context: &RequestContext,
    ) -> Result<Arc<dyn CheckpointStorage>> {
        let storage = self.inner.for_request(scope, id, context)?;
        self.storages.lock().unwrap().push(Arc::clone(&storage));
        Ok(storage)
    }
}

impl Recording {
    fn new(states: &States) -> Self {
        Self {
            inner: FoundryCheckpoints::new(Arc::new(states.clone())),
            storages: Storages::default(),
        }
    }

    fn last(&self) -> Arc<dyn CheckpointStorage> {
        Arc::clone(self.storages.lock().unwrap().last().unwrap())
    }
}

#[tokio::test]
async fn test_restore_uses_exact_cursor_instead_of_an_unrelated_later_checkpoint() {
    let (states, calls) = (States::default(), Notes::default());
    let checkpoints = Recording::new(&states);
    let caller = || {
        let calls = calls.clone();
        let host = host(&states, move || tickets(&calls), ticket_turn);
        Caller::local(host.checkpoints(Arc::new(checkpoints.clone())))
    };
    assert_eq!(
        turn(&caller().send(&ticket("T-1", false)).await.outputs()),
        1
    );
    let notes = Notes::default();
    let count = {
        let notes = notes.clone();
        move |ticket: Ticket, ctx: Context<(), Value>| {
            notes.add(ticket.ticket_id);
            async move {
                ctx.set_state("tickets", json!({"turns": 7, "last_ticket": "unrelated"}))?;
                Ok(())
            }
        }
    };
    let other = flow(
        "tickets",
        &Executor::function("ticket-start", count).unwrap(),
    );
    let storage = checkpoints.last();
    let run = other
        .run(Ticket::new("unrelated"))
        .storage(Arc::clone(&storage));
    in_time(run).await.unwrap();
    assert_eq!(notes.all(), ["unrelated"]);
    let latest = storage.latest("tickets").await.unwrap().unwrap();
    assert_eq!(latest.state["tickets"]["last_ticket"], "unrelated");
    let outputs = caller().send(&ticket("T-2", false)).await.outputs();
    assert_eq!(turn(&outputs), 2);
    assert_eq!(outputs[0]["previous_ticket"], "T-1");
}

#[tokio::test]
async fn test_host_restarts_retain_state_according_to_the_reclaim_setting() {
    for deletes_old in [false, true] {
        let (states, calls) = (States::default(), Notes::default());
        let checkpoints = Recording::new(&states);
        let send = async |number: usize| {
            let own = calls.clone();
            let host = host(&states, move || tickets(&own), ticket_turn);
            let host = host.checkpoints(Arc::new(checkpoints.clone()));
            let caller = Caller::local(host.delete_old(deletes_old));
            let caller = call(&caller, &format!("call-{number}"));
            let reply = caller.send(&ticket(&format!("T-{number}"), false)).await;
            assert_eq!(turn(&reply.outputs()), number);
        };
        for number in 1..=5 {
            send(number).await;
        }
        // The turn before the current one stays.
        let kept: Vec<usize> = if deletes_old {
            vec![4, 5]
        } else {
            (1..=5).collect()
        };
        for number in 1..=5 {
            let status = states.status(&format!("call-{number}")).await;
            let expected = kept.contains(&number).then(|| "completed".to_owned());
            assert_eq!(status, expected);
        }
        assert_eq!(states.find("lineage-").await.len(), 1);
        let ids = checkpoints.last().list_ids("tickets").await.unwrap();
        assert_eq!(ids.len(), if deletes_old { 3 } else { 10 });
        let before = calls.all();
        for number in kept {
            send(number).await;
        }
        assert_eq!(calls.all(), before);
    }
}

#[tokio::test]
async fn test_graph_changes_fail_before_executor_dispatch() {
    for (name, id) in [("renamed", "ticket-start"), ("tickets", "renamed")] {
        let (states, calls) = (States::default(), Notes::default());
        let first = counting(&states, &calls)
            .send(&ticket("first", false))
            .await;
        assert_eq!(first.outputs().len(), 1);
        let own = calls.clone();
        let make = move || flow(name, &tickets_as(id, &own));
        let changed = Caller::local(host(&states, make, ticket_turn));
        let reply = changed.send(&ticket("second", false)).await;
        reply.assert_only(409, "workflow_conflict");
        assert_eq!(calls.all(), ["first/none"]);
    }
}

/// A value without a JSON form.
#[derive(Clone, Deserialize)]
struct Handle;

impl Serialize for Handle {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(S::Error::custom("no form"))
    }
}

impl WorkflowData for Handle {
    fn data_type() -> DataType {
        DataType::named("handle")
    }
}

#[tokio::test]
async fn test_nonserializable_output_is_a_visible_failure_without_done() {
    let make = || {
        let run = |_: Ticket, ctx: Context<(), Handle>| async move {
            ctx.output(Handle);
            Ok(())
        };
        flow("invalid-output", &Executor::function("start", run).unwrap())
    };
    for is_stream in [false, true] {
        let caller = Caller::local(host(&States::default(), make, ticket_turn));
        let reply = caller.send(&ticket("T-1", is_stream)).await;
        assert_eq!(reply.status, if is_stream { 200 } else { 500 });
        let text = reply.assert_only(500, "invalid_workflow_output");
        assert!(text.contains("JSON-serializable"));
    }
}

fn broken(kind: ErrorKind) -> Workflow {
    let run = move |_: Ticket, _: Context| async move {
        Err::<(), _>(Error::new(kind, "private provider-token and checkpoint-id").into())
    };
    let start = Executor::function("start", run).unwrap();
    WorkflowBuilder::new(&start).name("broken").build().unwrap()
}

#[tokio::test]
async fn test_workflow_failure_is_sanitized_and_never_reports_done() {
    for is_stream in [false, true] {
        for kind in [ErrorKind::Integration, ErrorKind::InvalidValue] {
            let make = move || broken(kind);
            let caller = Caller::local(host(&States::default(), make, ticket_turn));
            let reply = caller.send(&ticket("T-1", is_stream)).await;
            assert_eq!(reply.status, if is_stream { 200 } else { 500 });
            let text = reply.assert_only(500, "workflow_invocation_failed");
            assert_eq!(text, "Workflow invocation failed.");
            assert!(!reply.body.contains("private"));
        }
    }
}

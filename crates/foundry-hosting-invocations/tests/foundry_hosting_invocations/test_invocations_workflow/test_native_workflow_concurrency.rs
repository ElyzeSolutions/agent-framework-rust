//! Two requests for one session.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_foundry_hosting::StoreErrorKind;
use agent_framework_testkit::in_time;
use agent_framework_workflows::{Context, Executor, Workflow};
use tokio::sync::Semaphore;

use super::{call, ticket};
use crate::support::flows::{Notes, Ticket, flow, host, ticket_turn, tickets};
use crate::support::states::States;
use crate::support::{Caller, until};

#[tokio::test(start_paused = true)]
async fn test_partial_claim_is_repaired_and_reported_as_blocked() {
    let states = States::default();
    let caller = |states: &States| {
        let host = host(states, || tickets(&Notes::default()), ticket_turn);
        Caller::local(host)
    };
    // The process stops after its first write.
    let is_first = AtomicBool::new(true);
    states.fail_put(move |_, _| {
        let is_first = is_first.swap(false, Ordering::SeqCst);
        (!is_first).then_some(StoreErrorKind::Unavailable)
    });
    let first = call(&caller(&states), "interrupted");
    let reply = first.send(&ticket("T-1", false)).await;
    reply.assert_only(500, "workflow_invocation_failed");
    states.repair();
    assert_eq!(states.status("interrupted").await, None);
    let owner = states.find("lineage-").await.remove(0)["owner"].clone();
    assert!(owner.is_string());

    let reply = caller(&states).send(&ticket("T-1", false)).await;
    let text = reply.assert_only(409, "workflow_blocked");
    assert!(text.contains("start a new Foundry sandbox"));
    let status = states.status("interrupted").await;
    assert_eq!(status.as_deref(), Some("blocked"));
    assert_eq!(states.find("response-").await[0]["owner"], owner);
    assert_eq!(states.find("lineage-").await[0]["blocked"], true);
}

/// The ticket `first` waits for a sign.
fn waiting(runs: &Notes, go: &Arc<Semaphore>) -> Workflow {
    let (runs, go) = (runs.clone(), Arc::clone(go));
    let run = move |ticket: Ticket, ctx: Context<(), String>| {
        let go = Arc::clone(&go);
        runs.add(&*ticket.ticket_id);
        async move {
            if ticket.ticket_id == "first" {
                go.acquire().await.unwrap().forget();
            }
            ctx.output(ticket.ticket_id);
            Ok(())
        }
    };
    flow("concurrent", &Executor::function("start", run).unwrap())
}

#[tokio::test]
async fn test_second_request_for_a_busy_session_is_rejected_before_dispatch() {
    for is_stream in [false, true] {
        for is_same_host in [false, true] {
            let (states, runs) = (States::default(), Notes::default());
            let go = Arc::new(Semaphore::new(0));
            let container = || {
                let (runs, go) = (runs.clone(), Arc::clone(&go));
                Caller::local(host(&states, move || waiting(&runs, &go), ticket_turn))
            };
            let caller = container();
            let first = call(&caller, "call-first");
            let first =
                tokio::spawn(async move { first.send(&ticket("first", false)).await.outputs() });
            until(|| runs.all().len() == 1).await;
            let other = if is_same_host {
                caller.clone()
            } else {
                container()
            };
            let second = call(&other, "call-second");
            let second = second.send(&ticket("second", is_stream)).await;
            assert!(!second.is_stream());
            if is_same_host {
                second.assert_locked();
            } else {
                // Another container finds the claim in the store.
                second.assert_only(409, "workflow_conflict");
            }
            assert_eq!(runs.all(), ["first"]);
            go.add_permits(1);
            assert_eq!(in_time(first).await.unwrap(), ["first"]);
            // The caller can send the refused request again.
            let retry = call(&caller, "call-retry");
            let retry = retry.send(&ticket("second", is_stream)).await;
            assert_eq!(retry.outputs(), ["second"]);
            assert_eq!(runs.all(), ["first", "second"]);
        }
    }
}

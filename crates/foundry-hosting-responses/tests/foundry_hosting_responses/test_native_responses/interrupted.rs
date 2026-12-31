//! Workflows that somebody stops, or that break. Only complete rounds count.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::Message;
use agent_framework_foundry_hosting::StoreErrorKind;
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use super::recovery::{hold_text, recovering, start, until_saved};
use crate::support::Reader;
use crate::support::flows::{FlowCaller, Flows, Notes, broken, texts};
use crate::support::graphs::{counted, going_down, say};
use crate::support::signal::Signal;

fn waiting() -> Flows {
    let last = Signal::default();
    recovering(counted(move || going_down(&Notes::default(), &last)))
}

async fn cancel(caller: &FlowCaller, id: &str) {
    let path = format!("/responses/{id}/cancel");
    let answer = caller.0.ask("POST", &path, "").await;
    assert_eq!(answer.status(), 200);
}

/// The texts in the saved state of a turn that is closed.
async fn closed(flows: &Flows, id: &str) -> Vec<String> {
    flows.states.until_status(id, "blocked").await;
    let record = flows.states.record(id).await.unwrap();
    texts(&record["snapshot"])
}

/// Goes down to zero and fails there. The first round fails when `at_once`.
fn failing(at_once: bool) -> Workflow {
    let step = move |step: i64, ctx: Context<i64, Message>| async move {
        ctx.output(say(&format!("Step {step}")));
        if step == 0 || at_once {
            return Err(broken("interrupted workflow").into());
        }
        ctx.send(step - 1);
        Ok(())
    };
    let start = Executor::function("failing", step).unwrap();
    let build = WorkflowBuilder::new(&start).name("failing");
    build.edge(&start, &start).build().unwrap()
}

#[tokio::test]
async fn test_interruption_stages_only_completed_supersteps() {
    let flows = waiting();
    let caller = flows.caller();
    let id = start(&caller, "1").await;
    until_saved(&flows, &id, "Step 1").await;
    cancel(&caller, &id).await;
    assert_eq!(closed(&flows, &id).await, ["Step 1"]);

    // The caller goes away in the middle of a stream.
    let flows = waiting();
    let body = FlowCaller::body("1", json!({"stream": true}));
    let mut reader = Reader::new(flows.caller().0.open(&body).await);
    let created = reader.until("response.created").await;
    let id = created["response"]["id"].as_str().unwrap().to_owned();
    reader.until("response.output_item.done").await;
    until_saved(&flows, &id, "Step 1").await;
    drop(reader);
    assert_eq!(closed(&flows, &id).await, ["Step 1"]);

    for (at_once, expected) in [(false, vec!["Step 1"]), (true, vec![])] {
        let flows = recovering(counted(move || failing(at_once)));
        let caller = flows.caller();
        let id = start(&caller, "1").await;
        let answer = caller.0.until_done(&id).await;
        assert_eq!(answer["status"], "failed");
        assert_eq!(texts(&answer), expected);
        assert_eq!(closed(&flows, &id).await, expected);
        // Nobody knows what the lost round did, so nobody can go on from here.
        let more = json!({"previous_response_id": id});
        let next = caller.send("1", more).await;
        assert_eq!(next.answer()["status"], "failed");
    }
}

#[tokio::test]
async fn test_cancellation_during_stage_preserves_the_completed_pair() {
    let effects = Notes::default();
    let own = effects.clone();
    let flows = recovering(counted(move || going_down(&own, &Signal::given())));
    let hold = hold_text(&flows, "Step");
    let caller = flows.caller();
    let id = start(&caller, "0").await;
    hold.reached.seen().await;
    let release = hold.release.clone();
    tokio::join!(cancel(&caller, &id), async {
        tokio::task::yield_now().await;
        release.set();
    });
    assert_eq!(closed(&flows, &id).await, ["Step 0"]);
    assert_eq!(effects.all(), ["0"]);
    assert_eq!(caller.stored(&id).await["status"], "cancelled");
}

/// The state is saved, but the store says that it is not.
#[tokio::test]
async fn test_failed_stage_is_not_retried_after_the_pair_was_saved() {
    let effects = Notes::default();
    let own = effects.clone();
    let flows = counted(move || going_down(&own, &Signal::given()));
    let count = Arc::new(AtomicUsize::new(0));
    let own = Arc::clone(&count);
    flows.states.fail_after_put(move |_, value: &Value| {
        let has_text = value["snapshot"]["output"].to_string().contains("Step");
        let is_stage = value["status"] == "active" && has_text;
        is_stage.then(|| {
            own.fetch_add(1, Ordering::SeqCst);
            StoreErrorKind::Unavailable
        })
    });
    let reply = flows.caller().send("0", json!({"stream": true})).await;
    assert_eq!(reply.answer()["status"], "failed");
    assert!(reply.events_of("response.output_item.added").is_empty());
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(effects.all(), ["0"]);
    assert_eq!(closed(&flows, &reply.id()).await, ["Step 0"]);
}

//! A server that ends in the middle of a workflow, and the next one that goes on.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_foundry_hosting::WorkflowTurn;
use agent_framework_foundry_hosting_responses::ResponsesWorkflowHost;
use serde_json::{Value, json};

use super::sources::yes;
use crate::support::cites::pages;
use crate::support::flows::{FlowCaller, Flows, Notes, flow, texts, ticket_turn};
use crate::support::graphs::{
    FINAL, Pages, QUERY, Search, Steps, citing_in_steps, count_turn, counted, found, going_down,
    pausing, progress,
};
use crate::support::signal::Signal;
use crate::support::states::Hold;

const PAGES: &str = "_foundry_pending_url_citations";
const SEARCHES: &str = "_foundry_pending_search_calls";

/// Goes on after a restart.
pub(super) fn recovering(flows: Flows) -> Flows {
    flows.with(ResponsesWorkflowHost::recover_background)
}

pub(super) async fn start(caller: &FlowCaller, input: &str) -> String {
    let reply = caller.send(input, json!({"background": true})).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.id()
}

/// Waits until the workflow saved this text with its state.
pub(super) async fn until_saved(flows: &Flows, id: &str, text: &str) -> Value {
    let states = flows.states.clone();
    agent_framework_testkit::in_time(async {
        loop {
            let record = json!(states.record(id).await);
            if record["snapshot"].to_string().contains(text) {
                return record;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    })
    .await
}

/// Holds the first state of an answer with this text.
pub(super) fn hold_text(flows: &Flows, text: &'static str) -> Hold {
    let is_it = move |_: &str, value: &Value| {
        let output = &value["snapshot"]["output"];
        output.to_string().contains(text)
    };
    flows.states.hold_put(is_it)
}

/// The answer from the next server.
async fn after_restart(flows: &Flows, id: &str) -> Value {
    let (caller, _life) = flows.life();
    caller.0.until_done(id).await
}

#[tokio::test]
async fn test_pending_native_search_survives_workflow_shutdown_and_recovery() {
    let search = Search {
        result_gate: Signal::default(),
        ..Search::new("file_search")
    };
    let own = search.clone();
    let flows = recovering(counted(move || own.flow()));
    let (caller, life) = flows.life();
    let id = start(&caller, "1").await;
    let record = until_saved(&flows, &id, SEARCHES).await;
    assert_eq!(record["snapshot"]["output"], json!([]));
    let open = &record["snapshot"]["internal_metadata"][SEARCHES];
    assert!(open.to_string().contains(&format!("fs_{}", "a".repeat(48))));
    life.end().await;
    assert_eq!(search.effects.all(), ["1"]);
    assert_eq!(flows.states.status(&id).await.unwrap(), "active");
    search.result_gate.set();
    let answer = after_restart(&flows, &id).await;
    assert_eq!(answer["status"], "completed");
    assert_eq!(search.effects.all(), ["1", "0"]);
    let output = answer["output"].as_array().unwrap();
    assert_eq!(output.len(), 1);
    assert_eq!(output[0]["type"], "file_search_call");
    assert_eq!(output[0]["queries"], json!([QUERY]));
    assert_eq!(output[0]["results"], json!([found()]));
    let record = flows.states.record(&id).await.unwrap();
    assert!(!json!(record).to_string().contains(SEARCHES));
}

#[tokio::test]
async fn test_native_workflow_recovers_pending_sources() {
    let steps = Steps::new();
    let own = steps.clone();
    let make = move || citing_in_steps(Some(FINAL), &own).build().unwrap();
    let flows = recovering(counted(make));
    let (caller, life) = flows.life();
    let id = start(&caller, "1").await;
    steps.started.seen().await;
    until_saved(&flows, &id, PAGES).await;
    life.end().await;
    assert!(steps.stopped.is_set());
    steps.release.set();
    let answer = after_restart(&flows, &id).await;
    assert_eq!(answer["status"], "completed");
    assert_eq!(texts(&answer), ["Checking.", FINAL]);
    let messages = answer["output"].as_array().unwrap().iter();
    let messages: Vec<_> = messages.filter(|item| item["type"] == "message").collect();
    assert_eq!(messages[0]["content"][0]["annotations"], json!([]));
    assert_eq!(
        messages[1]["content"][0]["annotations"],
        json!(pages(FINAL))
    );
}

/// The round that ended counts, and its work does not happen again.
#[tokio::test]
async fn test_shutdown_pairs_completed_superstep_before_recovery() {
    for first in [0, 1] {
        let (effects, last) = (Notes::default(), Signal::default());
        let own = (effects.clone(), last.clone());
        let flows = recovering(counted(move || going_down(&own.0, &own.1)));
        // The server ends while the state of the first round is on its way into the store.
        let hold = hold_text(&flows, "Step");
        if first == 0 {
            last.set();
        }
        let (caller, life) = flows.life();
        let id = start(&caller, &first.to_string()).await;
        hold.reached.seen().await;
        let release = hold.release.clone();
        tokio::join!(life.end(), async {
            tokio::task::yield_now().await;
            release.set();
        });
        let record = flows.states.record(&id).await.unwrap();
        let own_text = format!("Step {first}");
        assert_eq!(texts(&record["snapshot"]), [own_text]);
        last.set();
        let answer = after_restart(&flows, &id).await;
        assert_eq!(answer["status"], "completed");
        let steps: Vec<i64> = (0..=first).rev().collect();
        let expected: Vec<_> = steps.iter().map(|step| format!("Step {step}")).collect();
        assert_eq!(texts(&answer), expected);
        let done: Vec<_> = steps.iter().map(ToString::to_string).collect();
        assert_eq!(effects.all(), done);
        let last = answer["output"].as_array().unwrap().last().unwrap();
        let notes = &last["content"][0]["annotations"];
        assert_eq!(*notes, json!(pages("Step 0")));
    }
}

#[tokio::test]
async fn test_shutdown_at_pending_request_preserves_sources_through_recovery_and_resume() {
    for is_approval in [false, true] {
        let flows = recovering(Flows::new(move || flow(&pausing(is_approval, Pages::Two))));
        let hold = hold_text(&flows, "Checking.");
        let (caller, life) = flows.life();
        let id = start(&caller, "cited").await;
        hold.reached.seen().await;
        let release = hold.release.clone();
        tokio::join!(life.end(), async {
            tokio::task::yield_now().await;
            release.set();
        });
        let record = json!(flows.states.record(&id).await);
        let open = record["snapshot"]["internal_metadata"][PAGES].to_string();
        assert!(open.contains("docs.python.org"));

        let (caller, _life) = flows.life();
        let answer = caller.0.until_done(&id).await;
        assert_eq!(answer["status"], "completed");
        assert_eq!(texts(&answer), ["Checking."]);
        let paused = caller.0.get(&format!("/responses/{id}")).await;
        assert_eq!(paused.parts()[0]["annotations"], json!([]));
        let last = caller.follow(yes(&paused, is_approval), &paused).await;
        assert_eq!(texts(&last.complete()), [FINAL]);
        assert_eq!(last.parts()[0]["annotations"], json!(pages(FINAL)));
    }
}

#[tokio::test]
async fn test_workflow_recovery_calls_the_factory_again_and_not_the_parser() {
    let built: Arc<Mutex<Vec<bool>>> = Arc::default();
    let parsed: Arc<Mutex<Vec<bool>>> = Arc::default();
    let (effects, last) = (Notes::default(), Signal::default());
    let own = (Arc::clone(&built), effects.clone(), last.clone());
    let flows = Flows::made_by(move |request| {
        own.0.lock().unwrap().push(request.is_recovery);
        Box::pin(std::future::ready(Ok(going_down(&own.1, &own.2))))
    });
    let own = Arc::clone(&parsed);
    let flows = recovering(flows.parse(move |request| {
        own.lock().unwrap().push(request.is_recovery);
        count_turn(request)
    }));
    let (caller, life) = flows.life();
    let id = start(&caller, "1").await;
    until_saved(&flows, &id, "Step 1").await;
    life.end().await;
    last.set();
    let answer = after_restart(&flows, &id).await;
    assert_eq!(texts(&answer), ["Step 1", "Step 0"]);
    assert_eq!(effects.all(), ["1", "0"]);
    assert_eq!(*built.lock().unwrap(), [false, true]);
    assert_eq!(*parsed.lock().unwrap(), [false]);
}

#[tokio::test]
async fn test_real_sdk_shutdown_and_restart_recovers_exact_background_output() {
    let steps = Steps::new();
    let own = steps.clone();
    let flows = recovering(counted(move || progress(&own)));
    let (caller, life) = flows.life();
    let id = start(&caller, "2").await;
    steps.started.seen().await;
    until_saved(&flows, &id, "output_text").await;
    life.end().await;
    assert!(steps.stopped.is_set());
    steps.release.set();
    let answer = after_restart(&flows, &id).await;
    assert_eq!(answer["status"], "completed");
    assert_eq!(texts(&answer), ["2", "1", "0"]);
    assert_eq!(answer["usage"]["total_tokens"], 6);
}

/// The answer in the state can be left out, but the state itself stays complete.
#[tokio::test]
async fn test_response_over_the_stored_output_limit_completes_and_the_workflow_continues() {
    for is_small in [false, true] {
        let flows = Flows::counting().with(move |host| {
            if is_small {
                host.stored_output(64)
            } else {
                host
            }
        });
        let caller = flows.caller();
        let first = caller.say(json!({"text": "one"}).to_string()).await;
        assert_eq!(
            first.output()[0]["output"],
            json!({"text": "one", "count": 1})
        );
        let record = json!(flows.states.record(&first.id()).await);
        assert_eq!(record["status"], "completed");
        let snapshot = &record["snapshot"];
        assert_eq!(snapshot["id"], first.id());
        assert_eq!(snapshot.get("output").is_none(), is_small);
        assert_eq!(snapshot["output_omitted"] == true, is_small);
        let second = json!({"text": "two"}).to_string();
        let second = caller.follow(second, &first).await;
        assert_eq!(
            second.output()[0]["output"],
            json!({"text": "two", "count": 2})
        );
    }
}

#[tokio::test]
async fn test_recovery_without_stored_output_fails_the_response_and_keeps_a_completed_turn() {
    for was_complete in [false, true] {
        let flows = recovering(Flows::counting()).with(|host| {
            let host = host.recover_background();
            host.stored_output(64)
        });
        // The first server is lost before the end of the turn, or after the turn but before its conversation is free.
        let saves = AtomicUsize::new(0);
        let hold = flows.states.hold_put(move |key, value| {
            if was_complete {
                return key.starts_with("lineage-") && value["owner"].is_null();
            }
            // The first of these saves is done, and the next one never comes.
            let is_pair =
                value["status"] == "active" && value["snapshot"]["output_omitted"] == true;
            is_pair && saves.fetch_add(1, Ordering::SeqCst) == 1
        });
        let lost = flows.clone();
        let reached = hold.reached.clone();
        let id: Arc<Mutex<String>> = Arc::default();
        let own = Arc::clone(&id);
        let work = move || async move {
            let caller = lost.caller();
            let answer = start(&caller, &json!({"text": "turn"}).to_string()).await;
            *own.lock().unwrap() = answer;
        };
        crate::support::crash::crash(work, move || reached.is_set()).await;
        hold.release.set();
        let id = id.lock().unwrap().clone();
        let caller = flows.caller();
        let answer = caller.0.until_done(&id).await;
        let text = answer["error"]["message"].as_str().unwrap();
        assert_eq!(answer["error"]["code"], "server_error");
        assert!(text.contains("max_stored_output_bytes"), "{text}");
        let more = json!({"previous_response_id": id});
        let next = json!({"text": "turn"}).to_string();
        let next = caller.send(next, more).await;
        if was_complete {
            assert!(text.contains("continue from this response"), "{text}");
            let expected = json!({"text": "turn", "count": 2});
            assert_eq!(next.output()[0]["output"], expected);
        } else {
            assert!(text.contains("Start a fresh workflow lineage"), "{text}");
            assert_eq!(flows.states.status(&id).await.unwrap(), "blocked");
            assert_eq!(next.answer()["status"], "failed");
        }
    }
}

#[tokio::test]
async fn test_native_workflow_rejects_unstored_background_recovery() {
    let notes = Notes::default();
    let own = notes.clone();
    let flows = recovering(Flows::counting().parse(move |request| {
        own.add("parsed");
        let turn: agent_framework_core::types::Result<WorkflowTurn> = ticket_turn(request);
        turn
    }));
    let more = json!({"store": false, "background": true});
    let reply = flows.caller().send("1", more).await;
    assert_eq!(reply.status, 400);
    assert_eq!(notes.len(), 0);
    assert!(flows.states.seen().is_empty());
}

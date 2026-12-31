//! The status of a run has the last events, and never more than the scheduler takes.

use agent_framework_workflows::{Context, Executor};
use serde_json::{Value, json};

use crate::bench::{Bench, Turn, single};

/// The most that the events and the open requests need together.
const MOST: usize = 512 * 1024;

/// A run that gives outputs of these sizes. Then it asks with a question of this size, or ends.
async fn shown(sizes: &[usize], question: usize) -> Turn {
    let sizes = sizes.to_vec();
    let mut bench = Bench::new(move || {
        let sizes = sizes.clone();
        let run = move |_: String, ctx: Context<(), String>| {
            for (number, size) in sizes.iter().enumerate() {
                ctx.output(format!("{number}:{}", "x".repeat(*size)));
            }
            if question > 0 {
                ctx.ask_with_id::<String, String>("approval", "p".repeat(question));
            }
            async { Ok(()) }
        };
        let node = Executor::builder("node").on(run);
        let node = node.on_answer(|_: String, _: String, _: Context<(), String>| async { Ok(()) });
        single("window", &node.build().unwrap())
    });
    let turn = bench.run("window", "root", json!("go")).await;
    bench.same_after_restart("root", &turn).await;
    let length = turn.status.to_string().len();
    // The names of the fields around the list also need some bytes.
    assert!(length <= MOST + 200, "{length}");
    turn
}

/// The numbers of the outputs in the status.
fn numbers(turn: &Turn) -> Vec<usize> {
    let events = turn.status["events"].as_array().unwrap().iter();
    let events = events.filter(|event| event["event"]["type"] == "output");
    let texts = events.map(|event| event["event"]["data"]["value"].as_str().unwrap());
    texts
        .map(|text| text.split_once(':').unwrap().0.parse().unwrap())
        .collect()
}

fn dropped(turn: &Turn) -> u64 {
    turn.status["events_dropped"].as_u64().unwrap_or_default()
}

#[tokio::test]
async fn build_event_window_within_budget_returns_full_list_from_zero() {
    let turn = shown(&[100; 5], 0).await;
    assert_eq!(numbers(&turn), [0, 1, 2, 3, 4]);
    assert_eq!(turn.status.get("events_dropped"), None);
}

#[tokio::test]
async fn build_event_window_exceeds_budget_trims_oldest_and_stays_under_cap() {
    let turn = shown(&[64 * 1024; 20], 0).await;
    let numbers = numbers(&turn);
    let first = numbers[0];
    assert!(first > 0, "{numbers:?}");
    assert_eq!(numbers, (first..20).collect::<Vec<_>>());
    assert!(dropped(&turn) > 0);
}

#[tokio::test]
async fn build_event_window_single_oversized_event_returns_empty_window_at_end() {
    let turn = shown(&[MOST + 1], 0).await;
    assert_eq!(numbers(&turn), [0; 0]);
    assert!(dropped(&turn) > 0);
    // The output itself is in the result.
    assert_eq!(turn.texts()[0].len(), MOST + 3);
}

#[tokio::test]
async fn build_event_window_oversized_tail_event_then_small_events_excludes_oversized_event() {
    let turn = shown(&[100, MOST + 1, 100, 100], 0).await;
    assert_eq!(numbers(&turn), [2, 3]);
}

#[tokio::test]
async fn build_event_window_large_pending_events_shrink_window_to_leave_room() {
    let sizes = [32 * 1024; 15];
    let alone = numbers(&shown(&sizes, 0).await).len();
    let turn = shown(&sizes, 100 * 1024).await;
    assert!(numbers(&turn).len() < alone);
    assert_eq!(turn.requests(), ["approval"]);
    let question = &turn.status["pending_requests"][0]["data"]["value"];
    assert_eq!(question.as_str().map(str::len), Some(100 * 1024));
}

#[tokio::test]
async fn trim_live_status_to_budget_large_pending_added_to_published_window_shrinks_and_stays_under_cap()
 {
    let sizes = [60 * 1024; 20];
    let before = shown(&sizes, 0).await;
    let after = shown(&sizes, 200 * 1024).await;
    assert!(dropped(&after) > dropped(&before));
    assert_eq!(numbers(&after).last(), Some(&19));
    let is_empty = |value: &Value| value.as_array().is_some_and(Vec::is_empty);
    assert!(!is_empty(&after.status["events"]));
}

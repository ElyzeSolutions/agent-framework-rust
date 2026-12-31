//! The status of a run has room for the last events. Open requests go first.

use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::bench::{Bench, Turn, asker, single};

/// The limit of the status, and a little for the names around the events.
const MOST: usize = 512 * 1024 + 200;

/// Gives one output for each size: its number and so many letters. Then it sends a text of the last size.
fn talker(sizes: &[usize], request: usize) -> Executor {
    let sizes = sizes.to_vec();
    let run = move |_: String, ctx: Context<String, String>| {
        for (index, size) in sizes.iter().enumerate() {
            ctx.output(format!("{index}:{}", "x".repeat(*size)));
        }
        if request > 0 {
            ctx.send("p".repeat(request));
        }
        async { Ok(()) }
    };
    Executor::function("talker", run).unwrap()
}

/// A workflow that gives outputs, and then asks with a text of this size.
fn asks(sizes: &[usize], request: usize) -> Workflow {
    let (talker, asker) = (talker(sizes, request), asker("asker", "approval"));
    let build = WorkflowBuilder::new(&talker).name("window");
    build.edge(&talker, &asker).build().unwrap()
}

async fn run(make: impl Fn() -> Workflow + Send + Sync + 'static) -> Turn {
    let mut bench = Bench::new(make);
    let turn = bench.run("window", "root", json!("go")).await;
    bench.same_after_restart("root", &turn).await;
    turn
}

async fn speak(sizes: &'static [usize]) -> Turn {
    run(move || single("window", &talker(sizes, 0))).await
}

/// The numbers of the outputs that the status still has.
fn outputs(status: &Value) -> Vec<usize> {
    let events = status["events"].as_array().unwrap().iter();
    let texts = events.filter_map(|one| one["event"]["data"]["value"].as_str());
    let numbers = texts.filter_map(|text| text.split_once(':'));
    numbers.map(|(number, _)| number.parse().unwrap()).collect()
}

fn dropped(status: &Value) -> u64 {
    status["events_dropped"].as_u64().unwrap_or_default()
}

fn length(status: &Value) -> usize {
    status.to_string().len()
}

#[tokio::test]
async fn build_event_window_within_budget_returns_full_list_from_zero() {
    let status = speak(&[100; 5]).await.status;
    assert_eq!(
        (dropped(&status), outputs(&status)),
        (0, vec![0, 1, 2, 3, 4])
    );
}

#[tokio::test]
async fn build_event_window_exceeds_budget_trims_oldest_and_stays_under_cap() {
    let status = speak(&[20_000; 40]).await.status;
    assert!(dropped(&status) > 0);
    let found = outputs(&status);
    let first = found[0];
    assert!(first > 0 && first < 39, "{first}");
    assert_eq!(found, (first..40).collect::<Vec<_>>());
    assert!(length(&status) <= MOST, "{}", length(&status));
}

#[tokio::test]
async fn build_event_window_single_oversized_event_returns_empty_window_at_end() {
    let status = speak(&[600_000]).await.status;
    assert_eq!(outputs(&status).len(), 0);
    assert!(dropped(&status) > 0);
    assert!(length(&status) <= MOST);
}

#[tokio::test]
async fn build_event_window_oversized_tail_event_then_small_events_excludes_oversized_event() {
    let status = speak(&[100, 600_000, 100, 100]).await.status;
    assert_eq!(outputs(&status), [2, 3]);
    assert!(length(&status) <= MOST);
}

#[tokio::test]
async fn build_event_window_large_pending_events_shrink_window_to_leave_room() {
    // All events and the request go into the status, but not the request two times: once as an event, and once as a request.
    let turn = run(|| asks(&[10_000; 20], 200_000)).await;
    assert_eq!(turn.requests(), ["approval"]);
    assert!(dropped(&turn.status) > 0);
    assert!(length(&turn.status) <= MOST, "{}", length(&turn.status));
}

#[tokio::test]
async fn trim_live_status_to_budget_within_budget_leaves_status_unchanged() {
    let turn = run(|| asks(&[100; 5], 100)).await;
    assert_eq!(turn.requests(), ["approval"]);
    assert_eq!(dropped(&turn.status), 0);
    assert_eq!(outputs(&turn.status), [0, 1, 2, 3, 4]);
}

#[tokio::test]
async fn trim_live_status_to_budget_large_pending_added_to_published_window_shrinks_and_stays_under_cap()
 {
    let mut bench = Bench::new(|| asks(&[20_000; 40], 100_000));
    let start = bench.start("window", "root", json!("go")).await;
    let before = bench.step("root", start.only()).await;
    let first = outputs(&before.status)[0];
    assert!(first > 0);
    let after = bench.step("root", before.only()).await;
    assert_eq!(after.requests(), ["approval"]);
    assert!(length(&after.status) <= MOST, "{}", length(&after.status));
    let left = outputs(&after.status);
    assert!(left[0] > first && left.last() == Some(&39), "{left:?}");
}

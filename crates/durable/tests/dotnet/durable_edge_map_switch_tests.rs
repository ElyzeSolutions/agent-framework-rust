//! Several groups of edges from one executor: each one decides on its own.

use agent_framework_workflows::{Condition, Executor, Switch, Workflow, WorkflowBuilder};
use serde_json::json;

use crate::bench::{Bench, Notes, noted, pass};

fn when(name: &str, is_right: fn(i64) -> bool) -> Condition {
    Condition::new(name, move |text: &String| text.parse().is_ok_and(is_right))
}

/// Sends a number from `router`, and gives the executors that got it.
async fn reached(
    number: i64,
    make: impl Fn(&Executor, &Notes) -> Workflow + Send + Sync + 'static,
) -> Vec<String> {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || make(&pass("router"), &kept));
    let turn = bench.run("edges", "root", json!(number.to_string())).await;
    assert!(turn.end.is_some(), "{turn:?}");
    let notes = notes.sorted().into_iter();
    notes
        .map(|note| note.split(':').next().unwrap().to_owned())
        .collect()
}

fn even_or_odd(notes: &Notes) -> Switch {
    let switch = Switch::new().case(when("even", |n| n % 2 == 0), &noted("even", notes));
    switch.otherwise(&noted("odd", notes))
}

#[tokio::test]
async fn route_message_switch_with_sibling_direct_edge_delivers_to_selected_case_and_sibling() {
    let make = |router: &Executor, notes: &Notes| {
        let build = WorkflowBuilder::new(router).name("edges");
        let build = build.switch(router, even_or_odd(notes));
        build.edge(router, &noted("audit", notes)).build().unwrap()
    };
    assert_eq!(reached(4, make).await, ["audit", "even"]);
}

#[tokio::test]
async fn route_message_multiple_switches_from_same_source_honors_each_independently() {
    let make = |router: &Executor, notes: &Notes| {
        let positive = Switch::new().case(when("positive", |n| n > 0), &noted("positive", notes));
        let positive = positive.otherwise(&noted("other", notes));
        let build = WorkflowBuilder::new(router).name("edges");
        let build = build.switch(router, positive);
        build.switch(router, even_or_odd(notes)).build().unwrap()
    };
    assert_eq!(reached(4, make).await, ["even", "positive"]);
    assert_eq!(reached(-3, make).await, ["odd", "other"]);
}

#[tokio::test]
async fn route_message_switch_with_conditional_sibling_edge_honors_sibling_condition() {
    let make = |router: &Executor, notes: &Notes| {
        let build = WorkflowBuilder::new(router).name("edges");
        let build = build.switch(router, even_or_odd(notes));
        let is_large = when("large", |n| n > 3);
        let build = build.edge_when(router, &noted("audit", notes), is_large);
        build.build().unwrap()
    };
    assert_eq!(reached(4, make).await, ["audit", "even"]);
    assert_eq!(reached(2, make).await, ["even"]);
}

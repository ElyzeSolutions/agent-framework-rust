//! Which executors get a message.

use agent_framework_workflows::{Condition, Context, Executor, Switch, WorkflowBuilder};
use serde_json::json;

use crate::bench::Bench;

fn router() -> Executor {
    let run = |number: i64, ctx: Context<i64>| {
        ctx.send(number);
        async { Ok(()) }
    };
    Executor::function("router", run).unwrap()
}

fn sink(id: &str) -> Executor {
    Executor::function(id, |_: i64, _: Context| async { Ok(()) }).unwrap()
}

fn when(name: &str, test: fn(i64) -> bool) -> Condition {
    Condition::new(name, move |number: &i64| test(*number))
}

/// Sends the number, and gives the executors that ran after the router.
async fn route(
    number: i64,
    edges: fn(WorkflowBuilder, &Executor) -> WorkflowBuilder,
) -> Vec<String> {
    let mut bench = Bench::new(move || {
        let router = router();
        let build = WorkflowBuilder::new(&router).name("edges");
        edges(build, &router).build().unwrap()
    });
    let turn = bench.run("edges", "root", json!(number)).await;
    assert_eq!(turn.texts(), [""; 0]);
    let steps = bench.steps[1..].iter();
    let steps = steps.map(|name| name.trim_start_matches("dafx-edges-").to_owned());
    steps.collect()
}

fn parity(build: WorkflowBuilder, router: &Executor) -> WorkflowBuilder {
    let even = when("even", |number| number % 2 == 0);
    let switch = Switch::new().case(even, sink("even"));
    build.switch(router, switch.otherwise(sink("odd")))
}

#[tokio::test]
async fn route_message_switch_routes_to_matching_case_only() {
    assert_eq!(route(4, parity).await, ["even"]);
    assert_eq!(route(7, parity).await, ["odd"]);
}

#[tokio::test]
async fn route_message_no_case_matches_routes_to_default_executor_only() {
    let ran = route(5, |build, router| {
        let large = when("large", |number| number > 1000);
        let switch = Switch::new().case(large, sink("match"));
        build.switch(router, switch.otherwise(sink("default")))
    });
    assert_eq!(ran.await, ["default"]);
}

#[tokio::test]
async fn route_message_switch_with_sibling_direct_edge_delivers_to_selected_case_and_sibling() {
    let ran = route(4, |build, router| {
        parity(build, router).edge(router, sink("audit"))
    });
    assert_eq!(ran.await, ["even", "audit"]);
}

#[tokio::test]
async fn route_message_multiple_switches_from_same_source_honors_each_independently() {
    fn two(build: WorkflowBuilder, router: &Executor) -> WorkflowBuilder {
        let positive = when("positive", |number| number > 0);
        let switch = Switch::new().case(positive, sink("positive"));
        let build = build.switch(router, switch.otherwise(sink("not_positive")));
        parity(build, router)
    }
    assert_eq!(route(4, two).await, ["positive", "even"]);
    assert_eq!(route(-3, two).await, ["not_positive", "odd"]);
}

#[tokio::test]
async fn route_message_switch_with_conditional_sibling_edge_honors_sibling_condition() {
    fn audited(build: WorkflowBuilder, router: &Executor) -> WorkflowBuilder {
        let large = when("large", |number| number > 3);
        parity(build, router).edge_when(router, sink("audit"), large)
    }
    assert_eq!(route(4, audited).await, ["even", "audit"]);
    assert_eq!(route(2, audited).await, ["even"]);
}

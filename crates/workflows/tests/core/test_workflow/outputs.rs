//! Which outputs of executors are outputs of the workflow.

use agent_framework_workflows::{Context, Executor, RunnerContext, WorkflowBuilder};

use super::{Number, YES, aggregator, approver, number};
use crate::helpers::{execute, named, outputs, read};

/// Yields a number, and sends its message on.
fn passes(id: &str, output: i64) -> Executor {
    let handler = move |message: Number, ctx: Context<Number, i64>| async move {
        ctx.output(output);
        ctx.send(message);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

/// Only yields a number.
fn produces(id: &str, output: i64) -> Executor {
    let handler = move |_: Number, ctx: Context<Number, i64>| async move {
        ctx.output(output);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

#[tokio::test]
async fn test_output_executors_empty_yields_all_outputs() {
    let (a, b) = (passes("executor_a", 10), produces("executor_b", 20));
    let build = WorkflowBuilder::new(&a).edge(&a, &b);
    let result = build.build().unwrap().run(number(0)).await.unwrap();
    assert_eq!(result.outputs::<i64>(), [10, 20]);
    let events = named(result.events(), "output");
    let sources: Vec<_> = events.iter().filter_map(|one| one.executor_id()).collect();
    assert_eq!(sources, ["executor_a", "executor_b"]);
}

#[tokio::test]
async fn test_output_executors_filters_outputs_non_streaming() {
    let (a, b) = (passes("executor_a", 10), produces("executor_b", 20));
    let build = WorkflowBuilder::new(&a).output_from([&b]).edge(&a, &b);
    let result = build.build().unwrap().run(number(0)).await.unwrap();
    assert_eq!(result.outputs::<i64>(), [20]);
    let events = named(result.events(), "output");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].executor_id(), Some("executor_b"));
}

#[tokio::test]
async fn test_output_executors_filters_outputs_streaming() {
    let (a, b) = (passes("executor_a", 100), produces("executor_b", 200));
    let build = WorkflowBuilder::new(&a).output_from([&a]).edge(&a, &b);
    let (events, _) = read(build.build().unwrap().run(number(0)).stream()).await;
    let outputs = named(&events, "output");
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0].output::<i64>(), Some(100));
    assert_eq!(outputs[0].executor_id(), Some("executor_a"));
}

#[tokio::test]
async fn test_output_executors_with_multiple_specified_executors() {
    let (a, b) = (passes("executor_a", 1), passes("executor_b", 2));
    let c = produces("executor_c", 3);
    let build = WorkflowBuilder::new(&a).output_from([&a, &c]);
    let workflow = build.edge(&a, &b).edge(&b, &c).build().unwrap();
    let result = workflow.run(number(0)).await.unwrap();
    assert_eq!(result.outputs::<i64>(), [1, 3]);
}

#[tokio::test]
async fn test_output_executors_filtering_with_fan_in() {
    let worker = |id: &str, output: i64, add: i64| {
        let handler = move |message: Number, ctx: Context<Number, i64>| async move {
            ctx.output(output);
            ctx.send(number(message.data + add));
            Ok(())
        };
        Executor::function(id, handler).unwrap()
    };
    let start = worker("executor_start", 999, 5);
    let (a, b) = (worker("executor_a", 888, 10), worker("executor_b", 888, 20));
    let sum = aggregator("aggregator");
    let build = WorkflowBuilder::new(&start)
        .output_from([&sum])
        .fan_out(&start, [&a, &b])
        .fan_in([&a, &b], &sum);
    let result = build.build().unwrap().run(number(0)).await.unwrap();
    assert_eq!(result.outputs::<i64>(), [40]);
}

#[tokio::test]
async fn test_output_executors_filtering_with_run_responses() {
    let executor = approver("approval_executor");
    let build = WorkflowBuilder::new(&executor).output_from([&executor]);
    let workflow = build.build().unwrap();
    let result = workflow.run(number(42)).await.unwrap();
    assert_eq!(result.requests().len(), 1);
    let id = &result.requests()[0].request_id;
    let result = workflow.resume().answer(id, YES).await.unwrap();
    assert_eq!(result.outputs::<i64>(), [42]);
}

#[tokio::test]
async fn test_output_executors_filtering_with_run_responses_streaming() {
    let (executor, other) = (approver("approval_executor"), produces("other_executor", 1));
    let workflow = WorkflowBuilder::new(&executor)
        .edge(&executor, &other)
        .output_from([&other])
        .build()
        .unwrap();
    let (events, _) = read(workflow.run(number(99)).stream()).await;
    let requests = named(&events, "request_info");
    let [agent_framework_workflows::WorkflowEvent::Request(request)] = requests[..] else {
        panic!("no request in {events:?}");
    };
    let run = workflow.resume().answer(&request.request_id, YES);
    let (events, error) = read(run.stream()).await;
    assert!(error.is_none());
    assert_eq!(named(&events, "output").len(), 0);
}

#[tokio::test]
async fn test_output_executors_with_nonexistent_executor_id() {
    // The builder refuses this list, a host of its own can make it.
    let context = RunnerContext::new().designation(outputs(&["nonexistent_executor"]));
    let executor = produces("executor_a", 42);
    execute(&executor, number(0), &context).await.unwrap();
    assert_eq!(named(&context.take_events(), "output").len(), 0);
}

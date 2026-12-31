//! Messages, answers and the paths through a graph.

use agent_framework_core::types::{Content, ErrorKind};
use agent_framework_workflows::{
    Any, Condition, Context, EdgeGroupKind, Executor, RunState, Switch, WorkflowBuilder,
    WorkflowEvent,
};

use super::{Number, YES, aggregator, approver, counting_loop, increment, number, only, simple};
use crate::helpers::{named, read, soon};
use crate::logs::logs_during;

/// Asks for a content or for a number, and yields the answer.
fn asker() -> Executor {
    let build = Executor::builder("asker").on(|wants: String, ctx: Context| async move {
        if wants == "content" {
            ctx.ask_with_id::<_, Content>("content", wants);
        } else {
            ctx.ask_with_id::<_, i64>("typed", wants);
        }
        Ok(())
    });
    let build = build.on_answer(
        |_: String, answer: Content, ctx: Context<(), String>| async move {
            ctx.output(answer.as_text().unwrap_or_default().to_owned());
            Ok(())
        },
    );
    let build = build.on_answer(|_: String, _: i64, _: Context| async { Ok(()) });
    build.build().unwrap()
}

#[tokio::test]
async fn test_coerce_request_info_response_converts_content() {
    let workflow = only(&asker());
    workflow.run("content".to_owned()).await.unwrap();
    let run = workflow.resume().answer("content", "hello".to_owned());
    assert_eq!(run.await.unwrap().outputs::<String>(), ["hello"]);
}

#[tokio::test]
async fn test_coerce_request_info_response_rejects_mismatched_type() {
    let workflow = only(&asker());
    workflow.run("number".to_owned()).await.unwrap();
    let run = workflow.resume().answer("typed", "not-an-int".to_owned());
    let error = run.await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = "Response type mismatch for request ID typed";
    assert!(error.message().contains(text), "{error}");
    // The request is still open.
    let run = workflow.resume().answer("typed", 5_i64);
    assert_eq!(run.await.unwrap().final_state(), Some(RunState::Idle));
}

#[tokio::test]
async fn test_fresh_message_while_pending_advances_state_without_abandoning_requests() {
    let workflow = only(&approver("approver"));
    let first = workflow.run(number(1)).await.unwrap();
    let waiting = Some(RunState::IdleWithPendingRequests);
    assert_eq!(first.final_state(), waiting);
    let id = first.requests()[0].request_id.clone();

    let (second, logs) = logs_during(workflow.run(number(2)).into_future()).await;
    let logs = logs.join("\n");
    assert!(
        logs.contains("request_info event(s) are still pending"),
        "{logs}"
    );
    assert!(logs.contains("a fresh message"), "{logs}");
    assert_eq!(second.unwrap().final_state(), waiting);

    let third = workflow.resume().answer(id, YES).await.unwrap();
    assert_eq!(third.outputs::<i64>(), [2]);
}

#[tokio::test]
async fn test_workflow_run_streaming() {
    let workflow = counting_loop().build().unwrap();
    let (events, error) = soon(read(workflow.run(number(0)).stream())).await;
    assert!(error.is_none());
    let outputs = named(&events, "output");
    assert_eq!(outputs.last().unwrap().output::<i64>(), Some(10));
}

#[tokio::test]
async fn test_workflow_run_stream_not_completed() {
    let workflow = counting_loop().max_iterations(5).build().unwrap();
    let (_, error) = soon(read(workflow.run(number(0)).stream())).await;
    assert_eq!(error.unwrap().kind(), ErrorKind::WorkflowConvergence);
}

#[tokio::test]
async fn test_workflow_run() {
    let workflow = counting_loop().build().unwrap();
    let result = soon(workflow.run(number(0)).into_future()).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
    assert_eq!(result.outputs::<i64>(), [10]);
}

#[tokio::test]
async fn test_workflow_run_not_completed() {
    let workflow = counting_loop().max_iterations(5).build().unwrap();
    let error = workflow.run(number(0)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowConvergence);
}

#[tokio::test]
async fn test_fan_out() {
    let a = increment("executor_a", 10, 1);
    let (b, c) = (increment("executor_b", 1, 1), increment("executor_c", 2, 1));
    let build = WorkflowBuilder::new(&a).fan_out(&a, [&b, &c]);
    let result = build.build().unwrap().run(number(0)).await.unwrap();
    // Three executors begin and end, three rounds begin and end, and there is one output.
    assert_eq!(result.events().len(), 13);
    assert_eq!(result.final_state(), Some(RunState::Idle));
    assert_eq!(result.outputs::<i64>(), [1]);
}

#[tokio::test]
async fn test_fan_out_multiple_completed_events() {
    let a = increment("executor_a", 10, 1);
    let (b, c) = (increment("executor_b", 1, 1), increment("executor_c", 1, 1));
    let build = WorkflowBuilder::new(&a).fan_out(&a, [&b, &c]);
    let result = build.build().unwrap().run(number(0)).await.unwrap();
    // The two outputs come in the second round, which is the last one.
    assert_eq!(result.events().len(), 12);
    assert_eq!(result.outputs::<i64>().len(), 2);
}

#[tokio::test]
async fn test_fan_in() {
    let [a, b, c] = ["executor_a", "executor_b", "executor_c"].map(|id| increment(id, 10, 1));
    let build = WorkflowBuilder::new(&a)
        .fan_out(&a, [&b, &c])
        .fan_in([&b, &c], aggregator("aggregator"));
    let result = build.build().unwrap().run(number(0)).await.unwrap();
    assert_eq!(result.events().len(), 15);
    assert_eq!(result.final_state(), Some(RunState::Idle));
    assert_eq!(result.outputs::<i64>(), [4]);
}

#[tokio::test]
async fn test_run_with_unhandled_input_type_raises() {
    let error = only(&simple()).run(42_i64).await.unwrap_err();
    let text = "cannot handle input of type 'integer'";
    assert!(error.message().contains(text), "{error}");
}

#[tokio::test]
async fn test_comprehensive_edge_groups_workflow() {
    let router = increment("router", 1000, 1);
    let (a, b) = (increment("proc_a", 1000, 1), increment("proc_b", 1000, 2));
    let hub = increment("fanout_hub", 1000, 1);
    let one = increment("parallel_1", 1000, 3);
    let two = increment("parallel_2", 1000, 5);
    let small = Condition::new("small", |message: &Number| message.data < 5);
    let workflow = WorkflowBuilder::new(&router)
        .switch(&router, Switch::new().case(small, &a).otherwise(&b))
        .edge(&a, &hub)
        .edge(&b, &hub)
        .fan_out(&hub, [&one, &two])
        .fan_in([&one, &two], aggregator("aggregator"))
        .build()
        .unwrap();

    // 2 → 3 → 4 → 5 → 8 and 10; 8 → 9 → 11 → 12 → 15 and 17.
    for (input, output) in [(2, 18), (8, 32)] {
        let result = workflow.run(number(input)).await.unwrap();
        assert_eq!(result.final_state(), Some(RunState::Idle));
        assert_eq!(result.outputs::<i64>(), [output]);
        assert!(result.events().len() >= 6);
    }
    let groups = workflow.graph().groups();
    let has = |wanted: fn(&EdgeGroupKind) -> bool| groups.iter().any(|group| wanted(group.kind()));
    assert!(has(|kind| matches!(kind, EdgeGroupKind::Switch { .. })));
    assert!(has(|kind| matches!(kind, EdgeGroupKind::FanOut { .. })));
    assert!(has(|kind| matches!(kind, EdgeGroupKind::FanIn)));
}

/// Yields its id and the number.
fn leaf(id: &str) -> Executor {
    let handler = |message: Number, ctx: Context<Any, String>| async move {
        ctx.output(format!("{}:{}", ctx.executor_id(), message.data));
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

#[tokio::test]
async fn test_workflow_switch_case_with_async_condition() {
    let router = increment("router", 1000, 1);
    let large = Condition::future("is_large", |message: Number| async move {
        tokio::task::yield_now().await;
        Ok(message.data > 5)
    });
    let switch = Switch::new()
        .case(large, leaf("large"))
        .otherwise(leaf("small"));
    let build = WorkflowBuilder::new(&router).switch(&router, switch);
    let workflow = build.build().unwrap();
    for (input, output) in [(10, "large:11"), (2, "small:3")] {
        let result = workflow.run(number(input)).await.unwrap();
        assert_eq!(result.final_state(), Some(RunState::Idle));
        assert_eq!(result.outputs::<String>(), [output]);
    }
}

#[tokio::test]
async fn test_switch_case_cases_can_share_a_target() {
    let router = increment("router", 1000, 0);
    let shared = leaf("shared");
    let is = |wanted: i64| Condition::new("is", move |message: &Number| message.data == wanted);
    let switch = Switch::new()
        .case(is(1), &shared)
        .case(is(2), &shared)
        .otherwise(leaf("fallback"));
    let build = WorkflowBuilder::new(&router).switch(&router, switch);
    let workflow = build.build().unwrap();
    for (input, output) in [(1, "shared:1"), (2, "shared:2"), (3, "fallback:3")] {
        let result = workflow.run(number(input)).await.unwrap();
        assert_eq!(result.outputs::<String>(), [output]);
    }
}

#[tokio::test]
async fn test_workflow_with_simple_cycle_and_exit_condition() {
    let (a, b) = (increment("exec_a", 6, 2), increment("exec_b", 1000, 1));
    let build = WorkflowBuilder::new(&a).edge(&a, &b).edge(&b, &a);
    let result = build.build().unwrap().run(number(2)).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
    // 2 → 4 → 5 → 7 → 8, and 8 is above the limit.
    assert_eq!(result.outputs::<i64>(), [8]);
    let worked = |id: &str| {
        let mut events = result.events().iter();
        events.any(|event| match event {
            WorkflowEvent::ExecutorInvoked { executor_id, .. }
            | WorkflowEvent::ExecutorCompleted { executor_id, .. } => &**executor_id == id,
            _ => false,
        })
    };
    assert!(worked("exec_a") && worked("exec_b"));
    assert!(result.events().len() >= 4);
}

#[test]
fn test_workflow_instance_can_be_reused_across_event_loops() {
    let echo = Executor::function(
        "echo",
        |text: String, ctx: Context<Any, String>| async move {
            ctx.output(text);
            Ok(())
        },
    );
    let workflow = only(&echo.unwrap());
    for text in ["a", "b"] {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let run = async { workflow.run(text.to_owned()).await };
        let result = runtime.block_on(run).unwrap();
        assert_eq!(result.final_state(), Some(RunState::Idle));
        assert_eq!(result.outputs::<String>(), [text]);
    }
}

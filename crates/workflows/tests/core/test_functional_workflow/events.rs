use std::time::Duration;

use agent_framework_core::types::ErrorKind;
use agent_framework_testkit::Recorder;
use agent_framework_workflows::{
    EventOrigin, FunctionWorkflow, RunContext, RunState, Step, WorkflowEvent,
};
use futures_util::StreamExt as _;

use super::{add_one, count, flow, names, only_step};
use crate::helpers::{named, read, states};
use crate::traces::telemetry;

mod test_event_emission {
    use super::*;

    #[tokio::test]
    async fn test_step_events_emitted() {
        let result = only_step(add_one()).build().run(5_i64).await.unwrap();
        let wanted = ["executor_invoked", "executor_completed", "output"];
        assert_eq!(names(&result), wanted);
    }

    #[tokio::test]
    async fn test_step_events_carry_executor_id() {
        let result = only_step(add_one()).build().run(5_i64).await.unwrap();
        let [invoked, completed, _] = result.events() else {
            panic!("{result:?}");
        };
        assert_eq!(invoked.executor_id(), Some("add_one"));
        assert_eq!(completed.executor_id(), Some("add_one"));
        let WorkflowEvent::ExecutorCompleted { data, .. } = completed else {
            panic!("{completed:?}");
        };
        assert_eq!(data[0].get::<i64>(), Some(6));
    }

    #[tokio::test]
    async fn test_status_events_in_timeline() {
        let result = only_step(add_one()).build().run(1_i64).await.unwrap();
        assert_eq!(result.states(), [RunState::InProgress, RunState::Idle]);
    }

    #[tokio::test]
    async fn test_final_state_is_idle() {
        let result = only_step(add_one()).build().run(1_i64).await.unwrap();
        assert_eq!(result.final_state(), Some(RunState::Idle));
    }

    #[tokio::test]
    async fn test_custom_event() {
        let workflow = flow(|number: i64, run: RunContext| async move {
            run.progress("custom_data".to_owned());
            run.emit("own", 7_i64);
            Ok(number)
        });
        let result = workflow.build().run(1_i64).await.unwrap();
        assert_eq!(result.intermediate_outputs::<String>(), ["custom_data"]);
        assert_eq!(names(&result), ["intermediate", "own", "output"]);
    }
}

mod test_parallel_execution {
    use super::*;

    fn parallel() -> FunctionWorkflow {
        let workflow = flow(|number: i64, run: RunContext| async move {
            let add = Step::new("slow_add", |number: i64, _| async move {
                tokio::time::sleep(Duration::from_millis(10)).await;
                Ok(number + 1)
            });
            let double = Step::new("slow_double", |number: i64, _| async move {
                tokio::time::sleep(Duration::from_millis(10)).await;
                Ok(number * 2)
            });
            let (added, doubled) =
                tokio::try_join!(run.step(&add, number), run.step(&double, number))?;
            Ok(vec![added, doubled])
        });
        workflow.build()
    }

    #[tokio::test]
    async fn test_parallel_tasks_with_gather() {
        let result = parallel().run(5_i64).await.unwrap();
        assert_eq!(result.outputs::<Vec<i64>>(), [[6, 10]]);
    }

    #[tokio::test]
    async fn test_parallel_events_all_emitted() {
        let result = parallel().run(3_i64).await.unwrap();
        assert_eq!(count(&result, "executor_invoked"), 2);
        assert_eq!(count(&result, "executor_completed"), 2);
    }
}

mod test_streaming {
    use super::*;

    #[tokio::test]
    async fn test_streaming_yields_events() {
        let workflow = only_step(add_one()).build();
        let (events, error) = read(workflow.run(5_i64).stream()).await;
        assert!(error.is_none());
        let names: Vec<&str> = events.iter().map(WorkflowEvent::name).collect();
        let wanted = [
            "started",
            "status",
            "executor_invoked",
            "executor_completed",
            "output",
            "status",
        ];
        assert_eq!(names, wanted);
    }

    #[tokio::test]
    async fn test_streaming_final_response() {
        let stream = only_step(add_one()).build().run(5_i64).stream();
        assert_eq!(stream.finish().await.unwrap().outputs::<i64>(), [6]);
    }

    #[tokio::test]
    async fn test_streaming_context_reports_streaming() {
        let workflow = flow(|_: i64, run: RunContext| async move { Ok(run.is_streaming()) });
        let workflow = workflow.build();
        let streamed = workflow.run(1_i64).stream().finish().await.unwrap();
        assert_eq!(streamed.outputs::<bool>(), [true]);
        let result = workflow.run(1_i64).await.unwrap();
        assert_eq!(result.outputs::<bool>(), [false]);
    }

    #[tokio::test]
    async fn test_abandoned_stream_finalizes_without_event_loop_error() {
        let workflow = only_step(add_one()).build();
        let mut stream = workflow.run(5_i64).stream();
        assert!(stream.next().await.unwrap().is_ok());
        drop(stream);
        let result = workflow.run(6_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [7]);
    }

    #[tokio::test]
    async fn test_nested_processing_span_parents_under_workflow_run() {
        let recorder = Recorder::start();
        let step = Step::new("traced_add", |number: i64, _| {
            let span = tracing::info_span!("executor.process", otel.name = "traced");
            async move { Ok(span.in_scope(|| number + 1)) }
        });
        let workflow = only_step(step).telemetry(telemetry(&recorder, false));
        let result = workflow.build().run(5_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [6]);
        let run = recorder.span("invoke_workflow wf");
        assert!(recorder.span("traced").is_in(&run));
    }

    #[tokio::test]
    async fn test_started_event_origin_is_framework_after_origin_manager_closes() {
        let mut stream = only_step(add_one()).build().run(5_i64).stream();
        let started = stream.next().await.unwrap().unwrap();
        assert_eq!(started.name(), "started");
        assert_eq!(started.origin(), EventOrigin::Framework);
        stream.finish().await.unwrap();
    }
}

mod test_error_handling {
    use super::super::fails;
    use super::*;

    fn failing() -> FunctionWorkflow {
        let step = Step::new("failing_step", |number: i64, _| async move {
            Err::<i64, _>(format!("step failed with {number}").into())
        });
        only_step(step).build()
    }

    #[tokio::test]
    async fn test_step_failure_propagates() {
        let result = failing().run(42_i64).await;
        fails(result, ErrorKind::Other, "step failed with 42");
    }

    #[tokio::test]
    async fn test_step_failure_emits_executor_failed() {
        let (events, error) = read(failing().run(42_i64).stream()).await;
        assert!(error.is_some());
        let failed = named(&events, "executor_failed");
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].executor_id(), Some("failing_step"));
    }

    #[tokio::test]
    async fn test_workflow_failure_emits_failed_status() {
        let workflow = flow(|_: i64, _| async { Err::<(), _>("workflow broke".into()) });
        let (events, error) = read(workflow.build().run(42_i64).stream()).await;
        assert!(error.unwrap().to_string().contains("workflow broke"));
        assert_eq!(named(&events, "failed").len(), 1);
        assert_eq!(states(&events), [RunState::InProgress, RunState::Failed]);
    }

    #[tokio::test]
    async fn test_invalid_params_message_and_responses() {
        let run = only_step(add_one()).build().run(1_i64);
        let result = run.answer("r1", "val".to_owned()).await;
        fails(result, ErrorKind::InvalidValue, "Cannot provide both");
    }

    #[tokio::test]
    async fn test_invalid_params_message_and_checkpoint() {
        let run = only_step(add_one()).build().run(1_i64);
        let result = run.checkpoint("abc").await;
        fails(result, ErrorKind::InvalidValue, "Cannot provide both");
    }

    #[tokio::test]
    async fn test_invalid_params_nothing() {
        let result = only_step(add_one()).build().resume().await;
        fails(result, ErrorKind::InvalidValue, "Must provide at least one");
    }
}

mod test_include_status_events {
    use super::*;

    #[tokio::test]
    async fn test_status_events_excluded_by_default() {
        let result = only_step(add_one()).build().run(1_i64).await.unwrap();
        assert_eq!(count(&result, "status"), 0);
        assert_eq!(result.states().len(), 2);
    }
}

mod test_executor_bypassed {
    use super::super::{counted, saved, stored, times};
    use super::*;

    #[tokio::test]
    async fn test_cached_step_emits_bypassed_event() {
        let (step, calls) = counted("tracked");
        let (workflow, storage) = stored(only_step(step));
        let result = workflow.run(5_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [6]);
        assert_eq!(count(&result, "executor_bypassed"), 0);
        let last = saved(&storage).await.pop().unwrap();
        let result = workflow.resume().checkpoint(last).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [6]);
        assert_eq!(times(&calls), 1);
        assert_eq!(names(&result), ["executor_bypassed", "output"]);
    }

    #[tokio::test]
    async fn test_bypassed_event_carries_cached_data() {
        let step = Step::new("compute", |number: i64, _| async move { Ok(number * 10) });
        let (workflow, storage) = stored(only_step(step));
        workflow.run(3_i64).await.unwrap();
        let last = saved(&storage).await.pop().unwrap();
        let result = workflow.resume().checkpoint(last).await.unwrap();
        let event = &result.events()[0];
        assert_eq!(event.name(), "executor_bypassed");
        assert_eq!(event.executor_id(), Some("compute"));
        assert_eq!(event.data().unwrap().get::<i64>(), Some(30));
    }
}

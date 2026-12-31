use serde::{Deserialize, Serialize};

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{FunctionWorkflow, RunContext, RunState, Step};

use super::{add_one, count, fails, flow, only_step};

fn renamed() -> Step<i64, i64> {
    Step::new("custom_name", |number, _| async move { Ok(number + 10) })
}

mod test_basic_execution {
    use super::*;

    #[tokio::test]
    async fn test_simple_sequential_pipeline() {
        let double = Step::new("double", |number: i64, _| async move { Ok(number * 2) });
        let workflow = flow(move |number: i64, run| {
            let double = double.clone();
            async move {
                let number = run.step(&add_one(), number).await?;
                run.step(&double, number).await
            }
        });
        let result = workflow.build().run(5_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [12]);
    }

    #[tokio::test]
    async fn test_workflow_with_string_data() {
        let upper = Step::new("to_upper", |text: String, _| async move {
            Ok(text.to_uppercase())
        });
        let workflow = flow(move |text: String, run| {
            let upper = upper.clone();
            async move { run.step(&upper, text).await }
        });
        let result = workflow.build().run("hello".to_owned()).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["HELLO"]);
    }

    #[tokio::test]
    async fn test_workflow_returns_result() {
        let result = only_step(add_one()).build().run(10_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [11]);
    }

    #[tokio::test]
    async fn test_workflow_custom_name() {
        let same = |number: i64, _| async move { Ok(number) };
        let workflow = FunctionWorkflow::builder("custom_wf", same).description("A test workflow");
        let workflow = workflow.build();
        assert_eq!(workflow.name(), "custom_wf");
        assert_eq!(workflow.description(), Some("A test workflow"));
    }
}

mod test_step_passthrough {
    use super::*;

    #[tokio::test]
    async fn test_step_works_outside_workflow() {
        assert_eq!(add_one().call(10).await.unwrap(), 11);
    }

    #[tokio::test]
    async fn test_named_step_outside_workflow() {
        assert_eq!(renamed().call(5).await.unwrap(), 15);
    }

    #[test]
    fn test_step_wrapper_name() {
        assert_eq!(add_one().name(), "add_one");
        assert_eq!(renamed().name(), "custom_name");
    }
}

mod test_state_management {
    use super::*;

    #[tokio::test]
    async fn test_get_set_state() {
        let workflow = flow(|number: i64, run: RunContext| async move {
            run.set_state("counter", number)?;
            Ok(run.get_state::<i64>("counter")?)
        });
        let result = workflow.build().run(42_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [42]);
    }

    #[tokio::test]
    async fn test_get_state_default() {
        let workflow = flow(|_: i64, run: RunContext| async move {
            let found = run.get_state::<String>("missing")?;
            Ok(found.unwrap_or_else(|| "default_val".to_owned()))
        });
        let result = workflow.build().run(1_i64).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["default_val"]);
    }
}

mod test_reserved_state_keys {
    use super::*;

    fn keeps(key: &'static str) -> FunctionWorkflow {
        let workflow = flow(move |number: i64, run: RunContext| async move {
            run.set_state(key, "v")?;
            assert_eq!(run.get_state::<String>(key)?.as_deref(), Some("v"));
            Ok(number)
        });
        workflow.build()
    }

    #[tokio::test]
    async fn test_underscore_key_rejected() {
        let result = keeps("_private").run(1_i64).await;
        fails(result, ErrorKind::InvalidValue, "reserved for framework");
    }

    #[tokio::test]
    async fn test_normal_key_still_works() {
        let result = keeps("normal_key").run(1_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [1]);
    }
}

mod test_control_flow {
    use super::*;

    #[derive(Serialize, Deserialize)]
    struct Classification {
        is_spam: bool,
    }

    #[tokio::test]
    async fn test_if_else_branching() {
        let workflow = flow(|email: String, run: RunContext| async move {
            let classify = Step::new("classify", |text: String, _| async move {
                let is_spam = text.to_lowercase().contains("spam");
                Ok(Classification { is_spam })
            });
            let normal = Step::new("process_normal", |text: String, _| async move {
                Ok(format!("processed: {text}"))
            });
            let quarantine = Step::new("quarantine", |text: String, _| async move {
                Ok(format!("quarantined: {text}"))
            });
            if run.step(&classify, email.clone()).await?.is_spam {
                run.step(&quarantine, email).await
            } else {
                run.step(&normal, email).await
            }
        });
        let workflow = workflow.build();
        for (email, wanted) in [
            ("Buy spam now!", "quarantined: Buy spam now!"),
            ("Hello friend", "processed: Hello friend"),
        ] {
            let result = workflow.run(email.to_owned()).await.unwrap();
            assert_eq!(result.outputs::<String>(), [wanted]);
        }
    }
}

mod test_nested_workflows {
    use super::*;

    #[tokio::test]
    async fn test_nested_workflow_as_task() {
        let inner = only_step(add_one()).build();
        let call = Step::new("call_inner", move |number: i64, _| {
            let run = inner.run(number);
            async move { Ok(run.await?.outputs::<i64>()[0]) }
        });
        let result = only_step(call).build().run(5_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [6]);
        // The steps of the inner workflow are not steps of the outer one.
        assert_eq!(count(&result, "executor_invoked"), 1);
    }
}

mod test_concurrency_guard {
    use futures_util::StreamExt as _;

    use super::*;

    #[tokio::test]
    async fn test_concurrent_run_raises() {
        let same = |number: i64, _| async move { Ok(number) };
        let workflow = flow(same).build();
        let mut stream = workflow.run(1_i64).stream();
        assert!(stream.next().await.unwrap().is_ok());
        let second = workflow.run(2_i64).await;
        fails(second, ErrorKind::Workflow, "already running");
        assert_eq!(stream.finish().await.unwrap().outputs::<i64>(), [1]);
    }

    #[tokio::test]
    async fn test_run_after_completion() {
        let workflow = flow(|number: i64, _| async move { Ok(number) }).build();
        for number in [1_i64, 2] {
            let result = workflow.run(number).await.unwrap();
            assert_eq!(result.outputs::<i64>(), [number]);
        }
    }
}

mod test_decorator_forms {
    use super::*;

    #[test]
    fn test_step_with_name() {
        assert_eq!(renamed().name(), "custom_name");
    }

    #[test]
    fn test_workflow_with_params() {
        let build = FunctionWorkflow::builder("custom", |_: i64, _| async { Ok(()) });
        let workflow = build.description("desc").build();
        assert_eq!(workflow.name(), "custom");
        assert_eq!(workflow.description(), Some("desc"));
    }
}

mod test_edge_cases {
    use super::*;

    #[tokio::test]
    async fn test_workflow_with_no_tasks() {
        let workflow = flow(|number: i64, _| async move { Ok(number * 2) });
        let result = workflow.build().run(5_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [10]);
    }

    #[tokio::test]
    async fn test_workflow_with_no_output() {
        let workflow = flow(|_: i64, _| async { Ok(()) }).build();
        let result = workflow.run(5_i64).await.unwrap();
        assert_eq!(result.output_values().len(), 0);
        let workflow = flow(|_: i64, _| async { Ok(None::<i64>) }).build();
        let result = workflow.run(5_i64).await.unwrap();
        assert_eq!(result.output_values().len(), 0);
    }

    #[tokio::test]
    async fn test_return_value_auto_yields_output() {
        let workflow = flow(|number: i64, _| async move { Ok(number * 3) });
        let result = workflow.build().run(5_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [15]);
    }

    #[tokio::test]
    async fn test_step_called_multiple_times() {
        let workflow = flow(|number: i64, run: RunContext| async move {
            let number = run.step(&add_one(), number).await?;
            let number = run.step(&add_one(), number).await?;
            run.step(&add_one(), number).await
        });
        let result = workflow.build().run(0_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [3]);
        assert_eq!(count(&result, "executor_invoked"), 3);
        assert_eq!(count(&result, "executor_completed"), 3);
    }
}

mod test_recovery_after_errors {
    use super::*;

    #[tokio::test]
    async fn test_run_after_failure_is_allowed() {
        let workflow = flow(|number: i64, _| async move {
            if number == 1 {
                return Err("boom".into());
            }
            Ok(number)
        });
        let workflow = workflow.build();
        fails(workflow.run(1_i64).await, ErrorKind::Other, "boom");
        let result = workflow.run(2_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [2]);
        assert_eq!(result.final_state(), Some(RunState::Idle));
    }
}

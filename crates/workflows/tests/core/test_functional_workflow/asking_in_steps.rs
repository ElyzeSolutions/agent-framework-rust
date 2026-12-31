//! Questions of steps.

use agent_framework_workflows::{RunContext, RunState, Step};
use serde_json::json;

use super::{count, counted, flow, is_paused, names, saved, stored, times};

fn text(text: &str) -> String {
    text.to_owned()
}

/// Shows a number and waits for a comment with the id `r1`.
fn comment() -> Step<i64, String> {
    Step::new("review", |number: i64, run: RunContext| async move {
        let feedback: String = run.ask_with_id("r1", json!({"val": number})).await?;
        Ok(format!("reviewed({number}):{feedback}"))
    })
}

mod test_request_info_in_step {
    use super::*;

    #[tokio::test]
    async fn test_step_with_run_context_injection() {
        let workflow =
            flow(|_: String, run: RunContext| async move { run.step(&comment(), 1).await });
        let workflow = workflow.build();
        let result = workflow.run(text("my doc")).await.unwrap();
        is_paused(&result);
        assert_eq!(result.requests().len(), 1);
        assert_eq!(result.requests()[0].request_id, "r1");
        let result = workflow.resume().answer("r1", text("LGTM")).await;
        assert_eq!(result.unwrap().outputs::<String>(), ["reviewed(1):LGTM"]);
    }

    #[tokio::test]
    async fn test_step_works_outside_workflow_with_explicit_ctx() {
        let step = Step::new("needs_ctx", |data: String, run: RunContext| async move {
            let value = run.get_state::<String>("key")?;
            Ok(format!(
                "{data}:{}",
                value.unwrap_or_else(|| text("default"))
            ))
        });
        let run = RunContext::detached();
        run.set_state("key", "hello").unwrap();
        assert_eq!(run.step(&step, text("data")).await.unwrap(), "data:hello");
        assert_eq!(step.call(text("data")).await.unwrap(), "data:default");
        // Nobody can answer here, so a question is an error and does not wait.
        let error = comment().call(1).await.unwrap_err().to_string();
        assert!(error.contains("cannot ask"), "{error}");
    }

    #[tokio::test]
    async fn test_get_run_context_inside_workflow() {
        // A function that the step calls finds the context without a parameter.
        fn helper() -> Option<String> {
            let run = RunContext::current()?;
            run.get_state("marker").ok()?
        }
        let step = Step::new("capture", |(), _| async move { Ok(helper()) });
        let workflow = flow(move |_: i64, run: RunContext| {
            let step = step.clone();
            async move {
                run.set_state("marker", "found")?;
                run.step(&step, ()).await
            }
        });
        let result = workflow.build().run(1_i64).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["found"]);
    }

    #[tokio::test]
    async fn test_get_run_context_outside_workflow() {
        assert!(RunContext::current().is_none());
    }
}

mod test_hitl_in_step_with_caching {
    use super::*;

    #[tokio::test]
    async fn test_response_only_resume_restores_state_from_cached_step() {
        let workflow = flow(|_: i64, run: RunContext| async move {
            let seed = Step::new("seed_state", |(), run: RunContext| async move {
                assert!(run.get_state::<String>("marker")?.is_none(), "it runs once");
                run.set_state("marker", "ok")?;
                Ok(text("seeded"))
            });
            let value = run.step(&seed, ()).await?;
            let answer: String = run.ask_with_id("r1", text("question")).await?;
            let marker = run.get_state::<String>("marker")?;
            Ok(format!("{marker:?}:{value}:{answer}"))
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(1_i64).await.unwrap());
        let result = workflow.resume().answer("r1", text("ok")).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["Some(\"ok\"):seeded:ok"]);
    }

    #[tokio::test]
    async fn test_preceding_step_bypassed_on_hitl_resume() {
        let (first, calls) = counted("step_a");
        let workflow = flow(move |number: i64, run: RunContext| {
            let first = first.clone();
            async move {
                let number = run.step(&first, number).await?;
                run.step(&comment(), number).await
            }
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(5_i64).await.unwrap());
        let result = workflow.resume().answer("r1", text("ok")).await.unwrap();
        assert_eq!(times(&calls), 1);
        assert_eq!(result.outputs::<String>(), ["reviewed(6):ok"]);
        assert_eq!(count(&result, "executor_bypassed"), 1);
    }

    #[tokio::test]
    async fn test_hitl_step_with_checkpoint_full_lifecycle() {
        let (first, calls) = counted("compute");
        let (workflow, storage) = stored(flow(move |number: i64, run: RunContext| {
            let first = first.clone();
            async move {
                let number = run.step(&first, number).await?;
                run.step(&comment(), number).await
            }
        }));
        is_paused(&workflow.run(3_i64).await.unwrap());
        let result = workflow.resume().answer("r1", text("LGTM")).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["reviewed(4):LGTM"]);
        let last = saved(&storage).await.pop().unwrap();
        let result = workflow.resume().checkpoint(last).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["reviewed(4):LGTM"]);
        let wanted = ["executor_bypassed", "executor_bypassed", "output"];
        assert_eq!(names(&result), wanted);
        assert_eq!(times(&calls), 1);
    }

    #[tokio::test]
    async fn test_none_response_in_step_request_info() {
        let step = Step::new("needs_feedback", |(), run: RunContext| async move {
            let answer: Option<String> = run.ask_with_id("r1", text("doc")).await?;
            Ok(format!("got:{answer:?}"))
        });
        let workflow = flow(move |_: i64, run: RunContext| {
            let step = step.clone();
            async move { run.step(&step, ()).await }
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(1_i64).await.unwrap());
        let result = workflow.resume().answer("r1", None::<String>).await;
        assert_eq!(result.unwrap().outputs::<String>(), ["got:None"]);
    }

    #[tokio::test]
    async fn test_step_hitl_does_not_emit_executor_failed() {
        let workflow =
            flow(|number: i64, run: RunContext| async move { run.step(&comment(), number).await });
        let result = workflow.build().run(1_i64).await.unwrap();
        assert_eq!(names(&result), ["executor_invoked", "request_info"]);
        let state = Some(RunState::IdleWithPendingRequests);
        assert_eq!(result.final_state(), state);
    }

    /// A step gives up its question and returns something else. The workflow still waits for the answer.
    #[tokio::test]
    async fn test_step_cannot_cache_swallowed_interruption() {
        let (counter, calls) = counted("unused");
        let step = Step::new("ask", move |(), run: RunContext| {
            let counter = counter.clone();
            async move {
                counter.call(0).await?;
                tokio::select! {
                    biased;
                    answer = run.ask_with_id::<_, i64>("y", text("y?")) => answer,
                    () = std::future::ready(()) => Ok(-1),
                }
            }
        });
        let workflow = flow(move |_: i64, run: RunContext| {
            let step = step.clone();
            async move { run.step(&step, ()).await }
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(1_i64).await.unwrap());
        let result = workflow.resume().answer("y", 5_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [5]);
        assert_eq!(times(&calls), 2);
    }

    #[tokio::test]
    async fn test_step_after_swallowed_interruption_does_not_self_await() {
        let (after, calls) = counted("after");
        let workflow = flow(move |number: i64, run: RunContext| {
            let after = after.clone();
            async move {
                tokio::select! {
                    biased;
                    answer = run.step(&super::super::ask_step(), ()) => { answer?; }
                    () = tokio::task::yield_now() => {}
                }
                run.step(&after, number).await
            }
        });
        let result = crate::helpers::soon(workflow.build().run(1_i64).into_future()).await;
        is_paused(&result.unwrap());
        assert_eq!(times(&calls), 0);
    }

    #[tokio::test]
    async fn test_state_after_swallowed_interruption_is_not_committed() {
        let workflow = flow(|_: i64, run: RunContext| async move {
            tokio::select! {
                biased;
                answer = run.ask_with_id::<_, i64>("y", text("y?")) => { answer?; }
                () = std::future::ready(()) => {}
            }
            let before = run.get_state::<String>("phase")?;
            run.set_state("phase", "after")?;
            Ok(format!("{before:?}"))
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(1_i64).await.unwrap());
        let result = workflow.resume().answer("y", 1_i64).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["None"]);
    }
}

//! How a kept result finds its call again.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{RunContext, Step};
use tokio::sync::Notify;

use super::{add_one, count, counted, fails, flow, is_paused, only_step, saved, stored, times};
use crate::helpers::shared;

fn text(text: &str) -> String {
    text.to_owned()
}

type Calls = Arc<Mutex<Vec<String>>>;

/// Writes its input down and gives it back.
fn echo(name: &str, calls: &Calls) -> Step<String, String> {
    let calls = Arc::clone(calls);
    Step::new(name, move |value: String, _| {
        calls.lock().unwrap().push(value.clone());
        async move { Ok(value) }
    })
}

mod test_step_replay_identity {
    use super::*;

    /// Two branches call the same step in the other order than in the source.
    #[tokio::test]
    async fn test_checkpoint_restore_preserves_concurrent_step_invocations() {
        let calls = Calls::default();
        let shared_step = echo("shared_step", &calls);
        let (workflow, storage) = stored(flow(move |_: String, run: RunContext| {
            let step = shared_step.clone();
            async move {
                let second_ran = Notify::new();
                let first = async {
                    second_ran.notified().await;
                    run.step(&step, text("A")).await
                };
                let second = async {
                    let result = run.step(&step, text("B")).await;
                    second_ran.notify_one();
                    result
                };
                let (first, second) = tokio::try_join!(first, second)?;
                Ok(vec![first, second])
            }
        }));
        let first = workflow.run(text("input")).await.unwrap();
        let last = saved(&storage).await.pop().unwrap();
        let again = workflow.resume().checkpoint(last).await.unwrap();
        assert_eq!(first.outputs::<Vec<String>>(), [["A", "B"]]);
        assert_eq!(again.outputs::<Vec<String>>(), [["A", "B"]]);
        assert_eq!(*calls.lock().unwrap(), ["B", "A"]);
    }

    #[tokio::test]
    async fn test_factory_generated_wrappers_with_opaque_state_replay_with_explicit_keys() {
        let calls = Calls::default();
        let make = |label: &'static str| {
            let calls = Arc::clone(&calls);
            let step = Step::new("generated", move |value: String, _| {
                calls.lock().unwrap().push(text(label));
                async move { Ok(format!("{label}:{value}")) }
            });
            step.key(move |_| text(label))
        };
        let (one, other) = (make("first"), make("second"));
        let (workflow, storage) = stored(flow(move |value: String, run: RunContext| {
            let (one, other) = (one.clone(), other.clone());
            async move {
                let (one, other) =
                    tokio::try_join!(run.step(&one, value.clone()), run.step(&other, value))?;
                Ok(vec![one, other])
            }
        }));
        let first = workflow.run(text("input")).await.unwrap();
        let last = saved(&storage).await.pop().unwrap();
        let again = workflow.resume().checkpoint(last).await.unwrap();
        let wanted = [["first:input", "second:input"]];
        assert_eq!(first.outputs::<Vec<String>>(), wanted);
        assert_eq!(again.outputs::<Vec<String>>(), wanted);
        assert_eq!(*calls.lock().unwrap(), ["first", "second"]);
    }

    #[tokio::test]
    async fn test_identical_generated_wrappers_do_not_cross_workflows() {
        for value in ["first", "second"] {
            let calls = Calls::default();
            let step = echo("generated", &calls);
            let (workflow, storage) = stored(flow(move |value: String, run: RunContext| {
                let step = step.clone();
                async move { run.step(&step, value).await }
            }));
            workflow.run(text(value)).await.unwrap();
            let last = saved(&storage).await.pop().unwrap();
            let again = workflow.resume().checkpoint(last).await.unwrap();
            assert_eq!(again.outputs::<String>(), [value]);
            assert_eq!(*calls.lock().unwrap(), [value]);
        }
    }

    #[tokio::test]
    async fn test_mutated_workflow_input_keeps_original_replay_identity() {
        let step = Step::new("mutate", |mut items: Vec<String>, _| async move {
            items.push(text("mutated"));
            Ok(items)
        });
        let (workflow, storage) = stored(flow(move |items: Vec<String>, run: RunContext| {
            let step = step.clone();
            async move { run.step(&step, items).await }
        }));
        workflow.run(vec![text("original")]).await.unwrap();
        let last = saved(&storage).await.pop().unwrap();
        let again = workflow.resume().checkpoint(last).await.unwrap();
        assert_eq!(again.outputs::<Vec<String>>(), [["original", "mutated"]]);
        assert_eq!(count(&again, "executor_bypassed"), 1);
    }

    /// A checkpoint of the first finished branch does not give its result to the other one.
    #[tokio::test]
    async fn test_intermediate_checkpoint_does_not_cross_branches() {
        let calls = Calls::default();
        let step = echo("shared_step", &calls);
        let (workflow, storage) = stored(flow(move |_: String, run: RunContext| {
            let step = step.clone();
            async move {
                let second_ran = Notify::new();
                let first = async {
                    second_ran.notified().await;
                    run.step(&step, text("A")).await
                };
                let second = async {
                    let result = run.step(&step, text("B")).await;
                    second_ran.notify_one();
                    result
                };
                let (first, second) = tokio::try_join!(first, second)?;
                Ok(vec![first, second])
            }
        }));
        workflow.run(text("input")).await.unwrap();
        let first = saved(&storage).await.remove(0);
        // The kept branch is ready at once here, so the other branch waits only for it.
        let again = workflow.resume().checkpoint(first).await.unwrap();
        assert_eq!(again.outputs::<Vec<String>>(), [["A", "B"]]);
        assert_eq!(*calls.lock().unwrap(), ["B", "A", "A"]);
    }

    #[tokio::test]
    async fn test_repeated_automatic_identity_uses_occurrences() {
        let (step, calls) = counted("echo");
        let (workflow, storage) = stored(flow(move |number: i64, run: RunContext| {
            let step = step.clone();
            async move {
                let first = run.step(&step, number).await?;
                Ok(vec![first, run.step(&step, number).await?])
            }
        }));
        workflow.run(1_i64).await.unwrap();
        let last = saved(&storage).await.pop().unwrap();
        let again = workflow.resume().checkpoint(last).await.unwrap();
        assert_eq!(again.outputs::<Vec<i64>>(), [[2, 2]]);
        assert_eq!(count(&again, "executor_bypassed"), 2);
        assert_eq!(times(&calls), 2);
    }

    #[tokio::test]
    async fn test_automatic_identity_ignores_explicit_context_keyword() {
        let step = Step::new("use_context", |value: String, run: RunContext| async move {
            let marker = run.get_state::<String>("marker")?;
            Ok(format!("{value}:{}", marker.unwrap()))
        });
        let (workflow, storage) = stored(flow(move |value: String, run: RunContext| {
            let step = step.clone();
            async move {
                run.set_state("marker", "ok")?;
                run.step(&step, value).await
            }
        }));
        workflow.run(text("input")).await.unwrap();
        let last = saved(&storage).await.pop().unwrap();
        let again = workflow.resume().checkpoint(last).await.unwrap();
        assert_eq!(again.outputs::<String>(), ["input:ok"]);
        assert_eq!(count(&again, "executor_bypassed"), 1);
    }

    #[tokio::test]
    async fn test_explicit_replay_key_must_be_non_empty() {
        let step = add_one().key(|_| String::new());
        let result = only_step(step).build().run(1_i64).await;
        fails(result, ErrorKind::InvalidValue, "non-empty string");
    }

    #[tokio::test]
    async fn test_explicit_replay_key_must_be_unique_per_run() {
        let workflow = flow(|number: i64, run: RunContext| async move {
            let step = add_one().key(|_| text("duplicate"));
            run.step(&step, number).await?;
            run.step(&step, number + 1).await
        });
        let result = workflow.build().run(1_i64).await;
        fails(result, ErrorKind::InvalidValue, "duplicate replay key");
    }

    #[tokio::test]
    async fn test_changed_step_definition_rejects_versioned_checkpoint() {
        let (workflow, storage) = stored(only_step(add_one().version("1")));
        workflow.run(1_i64).await.unwrap();
        let last = saved(&storage).await.pop().unwrap();
        let newer = only_step(add_one().version("2"));
        let newer = newer.checkpoints(shared(&storage)).build();
        let result = newer.resume().checkpoint(last).await;
        fails(result, ErrorKind::InvalidValue, "different step definition");
    }

    #[tokio::test]
    async fn test_mutable_step_result_isolated_across_response_replay() {
        let create = Step::new("create_items", |(), _| async { Ok(Vec::<String>::new()) });
        let workflow = flow(move |_: String, run: RunContext| {
            let create = create.clone();
            async move {
                let mut items = run.step(&create, ()).await?;
                items.push(text("after"));
                run.ask_with_id::<_, String>("continue", text("continue"))
                    .await?;
                Ok(items)
            }
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(text("input")).await.unwrap());
        let run = workflow.resume().answer("continue", text("yes"));
        let result = run.await.unwrap();
        assert_eq!(result.outputs::<Vec<String>>(), [["after"]]);
        assert_eq!(count(&result, "executor_invoked"), 0);
    }
}

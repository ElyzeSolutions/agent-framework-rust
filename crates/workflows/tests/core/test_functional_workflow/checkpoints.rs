use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_workflows::{
    CheckpointStorage, FunctionWorkflow, InMemoryCheckpointStorage, RunContext, Step,
    WorkflowCheckpoint,
};
use serde_json::json;
use tokio::sync::{Notify, Semaphore};

use super::{add_one, counted, fails, flow, is_paused, only_step, saved, stored, times};
use crate::helpers::shared;

fn text(text: &str) -> String {
    text.to_owned()
}

/// Tells that a save began, and lets each save wait for a permit.
struct SlowStorage {
    inner: InMemoryCheckpointStorage,
    began: Notify,
    permits: Semaphore,
}

impl SlowStorage {
    fn new(permits: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: InMemoryCheckpointStorage::new(),
            began: Notify::new(),
            permits: Semaphore::new(permits),
        })
    }
}

impl CheckpointStorage for SlowStorage {
    fn save<'a>(&'a self, checkpoint: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            self.began.notify_one();
            let _permit = self.permits.acquire().await.unwrap();
            self.inner.save(checkpoint).await
        })
    }

    fn load<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<WorkflowCheckpoint>> {
        self.inner.load(id)
    }

    fn list<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<Vec<WorkflowCheckpoint>>> {
        self.inner.list(name)
    }

    fn delete<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<bool>> {
        self.inner.delete(id)
    }
}

mod test_checkpointing {
    use super::*;

    #[tokio::test]
    async fn test_checkpoint_save_and_restore() {
        let (workflow, storage) = stored(only_step(add_one()));
        let result = workflow.run(5_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [6]);
        assert_eq!(saved(&storage).await.len(), 2);
    }

    #[tokio::test]
    async fn test_checkpoint_runtime_storage_override() {
        let storage = Arc::new(InMemoryCheckpointStorage::new());
        let run = only_step(add_one()).build().run(10_i64);
        let result = run.storage(shared(&storage)).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [11]);
        assert_eq!(saved(&storage).await.len(), 2);
    }

    #[tokio::test]
    async fn test_checkpoint_restore_replays_cached_tasks() {
        let (step, calls) = counted("counting_task");
        let (workflow, storage) = stored(only_step(step.key(i64::to_string)));
        workflow.run(5_i64).await.unwrap();
        let first = saved(&storage).await.remove(0);
        let result = workflow.resume().checkpoint(first).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [6]);
        assert_eq!(times(&calls), 1);
    }

    #[tokio::test]
    async fn test_checkpoint_hitl_resume() {
        let build = || {
            flow(|draft: String, run: RunContext| async move {
                let feedback: String = run.ask_with_id("req1", json!({"draft": draft})).await?;
                Ok(format!("Done: {feedback}"))
            })
        };
        let (workflow, storage) = stored(build());
        is_paused(&workflow.run(text("draft text")).await.unwrap());
        let id = saved(&storage).await.remove(0);
        // Another process knows only the storage.
        let other = build().checkpoints(shared(&storage)).build();
        let run = other.resume().checkpoint(id);
        let result = run.answer("req1", text("Approved!")).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["Done: Approved!"]);
    }

    #[tokio::test]
    async fn test_checkpoint_without_storage_raises() {
        let workflow = only_step(add_one()).build();
        let result = workflow.resume().checkpoint("nonexistent").await;
        fails(result, ErrorKind::InvalidValue, "provide a storage");
    }

    #[tokio::test]
    async fn test_checkpoint_preserves_state() {
        let build = || {
            flow(|_: i64, run: RunContext| async move {
                if run.get_state::<String>("key")?.is_none() {
                    run.set_state("key", "value")?;
                }
                let feedback: String = run.ask_with_id("r1", text("need info")).await?;
                let value: Option<String> = run.get_state("key")?;
                Ok(format!("{}:{feedback}", value.unwrap()))
            })
        };
        let (workflow, storage) = stored(build());
        is_paused(&workflow.run(1_i64).await.unwrap());
        let id = saved(&storage).await.remove(0);
        assert_eq!(storage.load(&id).await.unwrap().state["key"], "value");
        let other = build().checkpoints(shared(&storage)).build();
        let run = other.resume().checkpoint(id);
        let result = run.answer("r1", text("hello")).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["value:hello"]);
    }

    #[tokio::test]
    async fn test_per_step_checkpoint_enables_crash_recovery() {
        let (first, first_calls) = counted("slow_step1");
        let (counter, second_calls) = counted("counter");
        let second = Step::new("crashing_step2", move |number: i64, _| {
            let counter = counter.clone();
            async move {
                if counter.call(0).await? == 1 && number == 0 {
                    return Ok(0);
                }
                Ok(number * 2)
            }
        });
        let calls = Arc::clone(&second_calls);
        let (workflow, storage) = stored(flow(move |number: i64, run: RunContext| {
            let (first, second, calls) = (first.clone(), second.clone(), Arc::clone(&calls));
            async move {
                let number = run.step(&first, number).await?;
                if calls.load(Ordering::Relaxed) == 0 {
                    calls.fetch_add(1, Ordering::Relaxed);
                    return Err("simulated crash".into());
                }
                run.step(&second, number).await
            }
        }));
        let result = workflow.run(5_i64).await;
        fails(result, ErrorKind::Other, "simulated crash");
        let id = saved(&storage).await.remove(0);
        let result = workflow.resume().checkpoint(id).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [12]);
        assert_eq!(times(&first_calls), 1);
        assert_eq!(times(&second_calls), 2);
    }

    #[tokio::test]
    async fn test_per_step_checkpoint_chain() {
        let (workflow, storage) = stored(flow(|number: i64, run: RunContext| async move {
            let number = run.step(&add_one(), number).await?;
            let number = run.step(&add_one(), number).await?;
            run.step(&add_one(), number).await
        }));
        let result = workflow.run(0_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [3]);
        let all = storage.list("wf").await.unwrap();
        assert_eq!(all.len(), 4);
        let ids = all.iter().map(|one| Some(one.checkpoint_id.clone()));
        let before: Vec<_> = std::iter::once(None).chain(ids).take(4).collect();
        let links = all.into_iter().map(|one| one.previous_checkpoint_id);
        assert_eq!(links.collect::<Vec<_>>(), before);
    }

    #[tokio::test]
    async fn test_no_checkpoint_on_cache_hit() {
        let (workflow, storage) = stored(only_step(add_one()));
        workflow.run(5_i64).await.unwrap();
        let first = saved(&storage).await.remove(0);
        workflow.resume().checkpoint(first).await.unwrap();
        assert_eq!(saved(&storage).await.len(), 3);
    }

    #[tokio::test]
    async fn test_completed_parallel_step_is_checkpointed_when_sibling_fails() {
        let storage = SlowStorage::new(0);
        let (done, done_calls) = counted("done");
        let (flaky, flaky_calls) = counted("flaky");
        let slow = Arc::clone(&storage);
        let workflow = flow(move |number: i64, run: RunContext| {
            let (done, flaky) = (done.clone(), flaky.clone());
            let slow = Arc::clone(&slow);
            async move {
                let flaky = Step::new("flaky", move |number: i64, _| {
                    let (flaky, slow) = (flaky.clone(), Arc::clone(&slow));
                    async move {
                        if flaky.call(0).await? + number == 1
                            && slow.permits.available_permits() == 0
                        {
                            slow.began.notified().await;
                            slow.permits.add_permits(1);
                            return Err("sibling failure".into());
                        }
                        Ok(number + 2)
                    }
                });
                let (done, flaky) =
                    tokio::try_join!(run.step(&done, number), run.step(&flaky, number))?;
                Ok(vec![done, flaky])
            }
        });
        let workflow = workflow.checkpoints(shared(&storage)).build();
        let result = workflow.run(0_i64).await;
        fails(result, ErrorKind::Other, "sibling failure");
        let last = storage.latest("wf").await.unwrap().unwrap();
        let run = workflow.resume().checkpoint(last.checkpoint_id);
        assert_eq!(run.await.unwrap().outputs::<Vec<i64>>(), [[1, 2]]);
        assert_eq!((times(&done_calls), times(&flaky_calls)), (1, 2));
    }

    /// A step that is not finished does not change the checkpoint of another step, also when that one waits for its storage.
    #[tokio::test]
    async fn test_step_checkpoint_snapshots_state_before_scheduling_save() {
        let storage = SlowStorage::new(0);
        let slow = Arc::clone(&storage);
        let workflow = flow(move |number: i64, run: RunContext| {
            let slow = Arc::clone(&slow);
            async move {
                run.set_state("nested", json!({"items": []}))?;
                let done = Step::new("done", |number: i64, run: RunContext| async move {
                    run.set_state("done", true)?;
                    Ok(number + 1)
                });
                let change = Step::new("mutator", move |_: i64, run: RunContext| {
                    let slow = Arc::clone(&slow);
                    async move {
                        slow.began.notified().await;
                        run.set_state("nested", json!({"items": ["unfinished"]}))?;
                        run.set_state("unfinished", true)?;
                        slow.permits.add_permits(1);
                        Err::<i64, _>("sibling failure".into())
                    }
                });
                tokio::try_join!(run.step(&done, number), run.step(&change, number))
                    .map(|(done, _)| done)
            }
        });
        let workflow = workflow.checkpoints(shared(&storage)).build();
        let result = workflow.run(0_i64).await;
        fails(result, ErrorKind::Other, "sibling failure");
        let all = storage.list("wf").await.unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].state["done"], true);
        assert_eq!(all[0].state["nested"], json!({"items": []}));
        assert!(!all[0].state.contains_key("unfinished"));
    }

    /// The caller drops the run while a checkpoint waits for its storage.
    #[tokio::test]
    async fn test_caller_can_cancel_in_flight_checkpoint_save() {
        for phase in ["step", "failure", "pause"] {
            let storage = SlowStorage::new(0);
            let workflow = flow(move |number: i64, run: RunContext| async move {
                let other = async {
                    match phase {
                        "failure" => Err("sibling failure".into()),
                        "pause" => run.ask_with_id::<_, i64>("continue", text("?")).await,
                        _ => Ok(0),
                    }
                };
                tokio::try_join!(run.step(&add_one(), number), other).map(|(one, _)| one)
            });
            let workflow = workflow.checkpoints(shared(&storage)).build();
            let run = workflow.run(0_i64).into_future();
            tokio::select! {
                result = run => panic!("{phase}: {result:?}"),
                () = storage.began.notified() => {}
            }
            storage.permits.add_permits(9);
            assert_eq!(storage.list("wf").await.unwrap().len(), 0, "{phase}");
            let result = workflow.run(0_i64).await;
            assert_eq!(result.is_err(), phase == "failure");
        }
    }
}

mod test_checkpoint_validation {
    use super::*;

    /// Restores a checkpoint with this state.
    async fn restore(
        steps: serde_json::Value,
    ) -> Result<agent_framework_workflows::WorkflowResult> {
        let (workflow, storage) = stored(only_step(add_one()));
        let mut one = WorkflowCheckpoint::new("wf", workflow.signature_hash());
        let message = agent_framework_workflows::DataValue::new(1_i64);
        one.state.insert("_step_cache".into(), steps);
        one.state
            .insert("_original_message".into(), serde_json::to_value(message)?);
        let id = storage.save(&one).await?;
        workflow.resume().checkpoint(id).await
    }

    #[tokio::test]
    async fn test_checkpoint_signature_mismatch_raises() {
        let (workflow, storage) = stored(only_step(add_one()));
        let one = WorkflowCheckpoint::new("wf", "totally_different_hash");
        let id = storage.save(&one).await.unwrap();
        let result = workflow.resume().checkpoint(id).await;
        fails(result, ErrorKind::WorkflowCheckpoint, "not compatible");
    }

    #[tokio::test]
    async fn test_import_step_cache_malformed_key() {
        assert_eq!(restore(json!({})).await.unwrap().outputs::<i64>(), [2]);
        let result = restore(json!({"invalid_key_no_separator": 42})).await;
        fails(
            result,
            ErrorKind::WorkflowCheckpoint,
            "Corrupted step cache",
        );
    }

    #[tokio::test]
    async fn test_import_step_cache_rejects_malformed_versioned_key() {
        for key in [
            r#"v2::["auto","step","","identity",-1]"#,
            r#"v2::["auto","step","","identity"]"#,
            r#"v2::["explicit","step","","identity",0]"#,
            r#"v2::["other","step","","identity",0]"#,
            r#"v2::["auto","step",1,"identity",0]"#,
            "v2::[",
        ] {
            let result = restore(json!({ key: 42 })).await;
            fails(
                result,
                ErrorKind::WorkflowCheckpoint,
                "Corrupted step cache",
            );
        }
    }

    #[tokio::test]
    async fn test_step_cache_round_trips_versioned_and_legacy_keys() {
        let build = || {
            flow(|number: i64, run: RunContext| async move {
                let ask = Step::new("automatic", |number: i64, run: RunContext| async move {
                    run.ask::<_, i64>(number).await
                });
                let keyed = Step::new("explicit", |number: i64, _| async move { Ok(number) });
                let keyed = keyed.version("2").key(|_| text("key"));
                let number = run.step(&ask, number).await?;
                let number = run.step(&keyed, number).await?;
                run.ask::<_, i64>(number).await
            })
        };
        let (workflow, storage) = stored(build());
        workflow.run(1_i64).await.unwrap();
        workflow.resume().answer("auto::0", 5_i64).await.unwrap();
        let last = storage.latest("wf").await.unwrap().unwrap();
        let keys: Vec<&String> = last.state["_step_cache"]
            .as_object()
            .unwrap()
            .keys()
            .collect();
        assert_eq!(keys.len(), 2);
        assert!(keys.iter().all(|key| key.starts_with("v2::[")));
        let counts = &last.state["_step_cache_auto_request_info_counts"];
        let counts: Vec<_> = counts.as_object().unwrap().values().cloned().collect();
        assert!(counts.contains(&json!(1)) && counts.contains(&json!(0)));
        // The restored counts give the second question the same id.
        let other = build().checkpoints(shared(&storage)).build();
        let run = other.resume().checkpoint(last.checkpoint_id);
        let result = run.answer("auto::1", 9_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [9]);
    }
}

mod test_step_discovery_attribute_access {
    use super::*;

    /// Python reads the code of the function. In Rust the author gives a version.
    #[tokio::test]
    async fn test_signature_hash_changes_when_function_body_changes() {
        let hash = |name: &str, version: &str| {
            let build = FunctionWorkflow::builder(name, |number: i64, _| async move { Ok(number) });
            build.version(version).build().signature_hash().to_owned()
        };
        assert_eq!(hash("wf", "1"), hash("wf", "1"));
        assert_ne!(hash("wf", "1"), hash("wf", "2"));
        assert_ne!(hash("wf", "1"), hash("wf_b", "1"));
    }
}

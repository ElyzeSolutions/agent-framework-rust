//! What still happens when one part of the function asks and other parts work at the same time.

mod test_hitl_in_step_with_caching {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use agent_framework_core::types::ErrorKind;
    use agent_framework_workflows::{
        BoxError, CheckpointStorage as _, FunctionWorkflowBuilder, RunContext, Step,
    };
    use futures_util::future::{join_all, try_join_all};
    use tokio::sync::Notify;
    use tokio::task::{JoinSet, yield_now};

    use super::super::{add_one, ask_step, counted, fails, flow, is_paused, stored, times};
    use crate::helpers::soon;

    /// A step that waits for the signal and then gives 1.
    fn waits(name: &str, open: &Arc<Notify>) -> Step<(), i64> {
        let open = Arc::clone(open);
        Step::new(name, move |(), _| {
            let open = Arc::clone(&open);
            async move {
                open.notified().await;
                Ok(1)
            }
        })
    }

    /// A step that still works when the question comes.
    fn slow(name: &str) -> Step<(), i64> {
        Step::new(name, |(), _| async {
            for _ in 0..5 {
                yield_now().await;
            }
            Ok(1)
        })
    }

    async fn boom() -> Result<i64, BoxError> {
        yield_now().await;
        Err("boom".into())
    }

    fn fails_later() -> Step<(), i64> {
        Step::new("fail", |(), _| boom())
    }

    /// The question comes first, then the signal. The sibling still finishes, and its result is kept.
    #[tokio::test]
    async fn test_in_flight_gather_sibling_is_cached_before_pause_snapshot() {
        let open = Arc::new(Notify::new());
        let model = waits("model", &open);
        let (workflow, storage) = stored(flow(move |_: i64, run: RunContext| {
            let model = model.clone();
            async move {
                let (one, other) =
                    tokio::try_join!(run.step(&ask_step(), ()), run.step(&model, ()))?;
                Ok(vec![one, other])
            }
        }));
        let mut run = workflow.run(1_i64).into_future();
        let early = tokio::time::timeout(Duration::from_millis(20), &mut run).await;
        assert!(early.is_err(), "the run waits for the sibling");
        open.notify_one();
        is_paused(&soon(run).await.unwrap());
        let last = storage.latest("wf").await.unwrap().unwrap();
        let kept = last.state["_step_cache"].as_object().unwrap();
        assert_eq!(kept.values().collect::<Vec<_>>(), [1]);
        // Nobody opens the sibling again, so it must come from the kept results.
        let result = soon(workflow.resume().answer("y", 5_i64).into_future()).await;
        assert_eq!(result.unwrap().outputs::<Vec<i64>>(), [[5, 1]]);
    }

    /// Sets the flag when it is dropped.
    struct Dropped(Arc<AtomicBool>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    #[tokio::test]
    async fn test_cancelling_pause_settlement_cancels_tracked_sibling() {
        let dropped = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&dropped);
        let model = Step::new("model", move |(), _| {
            let guard = Dropped(Arc::clone(&flag));
            async move {
                let _guard = guard;
                std::future::pending::<Result<i64, BoxError>>().await
            }
        });
        let workflow = flow(move |_: i64, run: RunContext| {
            let model = model.clone();
            async move { tokio::try_join!(run.step(&ask_step(), ()), run.step(&model, ())).map(drop) }
        });
        let run = workflow.build().run(1_i64).into_future();
        let run = tokio::time::timeout(Duration::from_millis(20), run).await;
        assert!(run.is_err());
        assert!(dropped.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn test_detached_step_does_not_run_after_sibling_interrupts() {
        let open = Arc::new(Notify::new());
        let signal = Arc::clone(&open);
        let (late, calls) = counted("late");
        let workflow = flow(move |_: i64, run: RunContext| {
            let (late, signal, own) = (late.clone(), Arc::clone(&signal), run.clone());
            async move {
                tokio::spawn(async move {
                    signal.notified().await;
                    own.step(&late, 1).await
                });
                yield_now().await;
                run.step(&ask_step(), ()).await
            }
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(1_i64).await.unwrap());
        open.notify_waiters();
        for _ in 0..5 {
            yield_now().await;
        }
        assert_eq!(times(&calls), 0);
        let result = workflow.resume().answer("y", 5_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [5]);
    }

    #[tokio::test]
    async fn test_detached_task_cannot_mutate_state_after_swallowed_interruption() {
        let open = Arc::new(Notify::new());
        let signal = Arc::clone(&open);
        let workflow = flow(move |_: i64, run: RunContext| {
            let (signal, own) = (Arc::clone(&signal), run.clone());
            async move {
                tokio::spawn(async move {
                    signal.notified().await;
                    own.set_state("leaked", "yes")
                });
                yield_now().await;
                run.step(&ask_step(), ()).await?;
                Ok(run.get_state::<String>("leaked")?.is_some())
            }
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(1_i64).await.unwrap());
        open.notify_waiters();
        for _ in 0..5 {
            yield_now().await;
        }
        let result = workflow.resume().answer("y", 1_i64).await.unwrap();
        assert_eq!(result.outputs::<bool>(), [false]);
    }

    #[tokio::test]
    async fn test_pause_owned_task_cannot_mutate_state_after_step_finishes() {
        let sibling = slow("sibling");
        let (workflow, storage) = stored(flow(move |_: i64, run: RunContext| {
            let sibling = sibling.clone();
            async move {
                let branch = async {
                    let result = run.step(&sibling, ()).await;
                    run.set_state("leaked", "yes")?;
                    result
                };
                tokio::try_join!(run.step(&ask_step(), ()), branch).map(drop)
            }
        }));
        let run = workflow.run(1_i64).into_future();
        is_paused(&soon(run).await.unwrap());
        let last = storage.latest("wf").await.unwrap().unwrap();
        assert!(!last.state.contains_key("leaked"));
        assert_eq!(last.state["_step_cache"].as_object().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_pause_owned_task_cannot_start_step_after_step_finishes() {
        let sibling = slow("sibling");
        let (tail, calls) = counted("tail");
        let workflow = flow(move |_: i64, run: RunContext| {
            let (sibling, tail) = (sibling.clone(), tail.clone());
            async move {
                let branch = async {
                    let result = run.step(&sibling, ()).await?;
                    run.step(&tail, result).await
                };
                let (one, other) = tokio::try_join!(run.step(&ask_step(), ()), branch)?;
                Ok(vec![one, other])
            }
        });
        let workflow = workflow.build();
        let run = workflow.run(1_i64).into_future();
        is_paused(&soon(run).await.unwrap());
        assert_eq!(times(&calls), 0);
        let result = workflow.resume().answer("y", 1_i64).await.unwrap();
        assert_eq!(result.outputs::<Vec<i64>>(), [[1, 2]]);
        assert_eq!(times(&calls), 1);
    }

    #[tokio::test]
    async fn test_existing_pause_owned_branch_cannot_enter_first_step() {
        let (tail, calls) = counted("tail");
        let workflow = flow(move |_: i64, run: RunContext| {
            let tail = tail.clone();
            async move {
                let branch = async {
                    yield_now().await;
                    yield_now().await;
                    run.step(&tail, 1).await
                };
                let (one, other) = tokio::try_join!(run.step(&ask_step(), ()), branch)?;
                Ok(vec![one, other])
            }
        });
        let workflow = workflow.build();
        is_paused(&soon(workflow.run(1_i64).into_future()).await.unwrap());
        assert_eq!(times(&calls), 0);
        let result = workflow.resume().answer("y", 1_i64).await.unwrap();
        assert_eq!(result.outputs::<Vec<i64>>(), [[1, 2]]);
    }

    #[tokio::test]
    async fn test_handled_task_failure_does_not_replace_pause() {
        let workflow = flow(|_: i64, run: RunContext| async move {
            assert!(boom().await.is_err());
            run.step(&ask_step(), ()).await
        });
        is_paused(&workflow.build().run(1_i64).await.unwrap());
    }

    #[tokio::test]
    async fn test_concurrent_handled_step_failure_does_not_replace_pause() {
        let workflow = flow(|_: i64, run: RunContext| async move {
            let (answer, failed) =
                tokio::join!(run.step(&ask_step(), ()), run.step(&fails_later(), ()));
            assert!(failed.is_err());
            answer
        });
        is_paused(&workflow.build().run(1_i64).await.unwrap());
    }

    /// The run fails, and the question does not count.
    async fn goes_boom(build: FunctionWorkflowBuilder) {
        let workflow = build.build();
        let result = soon(workflow.run(1_i64).into_future()).await;
        fails(result, ErrorKind::Other, "boom");
        assert_eq!(workflow.open_requests(), []);
    }

    #[tokio::test]
    async fn test_nested_unhandled_sibling_failure_replaces_pause() {
        let outer = Step::new("outer", |(), run: RunContext| async move {
            tokio::try_join!(run.ask_with_id::<_, i64>("y", 1_i64), boom()).map(|(one, _)| one)
        });
        let nested = flow(move |_: i64, run: RunContext| {
            let outer = outer.clone();
            async move { run.step(&outer, ()).await }
        });
        goes_boom(nested).await;
    }

    #[tokio::test]
    async fn test_wait_for_wrapped_sibling_failure_replaces_pause() {
        goes_boom(flow(|_: i64, run: RunContext| async move {
            let both = async { tokio::try_join!(run.step(&ask_step(), ()), boom()) };
            let limit = Duration::from_secs(10);
            tokio::time::timeout(limit, both).await?.map(|(one, _)| one)
        }))
        .await;
    }

    #[tokio::test]
    async fn test_concurrent_unhandled_step_failure_replaces_pause() {
        goes_boom(flow(|_: i64, run: RunContext| async move {
            tokio::try_join!(run.step(&ask_step(), ()), run.step(&fails_later(), ())).map(drop)
        }))
        .await;
    }

    #[tokio::test]
    async fn test_concurrent_unhandled_plain_failure_replaces_pause() {
        goes_boom(flow(|_: i64, run: RunContext| async move {
            tokio::try_join!(run.step(&ask_step(), ()), boom()).map(drop)
        }))
        .await;
    }

    #[tokio::test]
    async fn test_concurrent_plain_failure_cancels_hanging_sibling() {
        let dropped = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&dropped);
        goes_boom(flow(move |_: i64, run: RunContext| {
            let guard = Dropped(Arc::clone(&flag));
            async move {
                let hang = async {
                    let _guard = guard;
                    std::future::pending::<Result<(), BoxError>>().await
                };
                tokio::try_join!(run.step(&ask_step(), ()), boom(), hang).map(drop)
            }
        }))
        .await;
        assert!(dropped.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn test_wrapped_request_info_pauses_and_resumes() {
        let workflow = flow(|_: i64, run: RunContext| async move {
            let limit = Duration::from_secs(10);
            let ask = ask_step();
            tokio::time::timeout(limit, run.step(&ask, ())).await?
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(1_i64).await.unwrap());
        let result = workflow.resume().answer("y", 5_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [5]);
    }

    #[tokio::test]
    async fn test_gather_shield_wrapped_request_info_pauses_and_resumes() {
        let workflow = flow(|_: i64, run: RunContext| async move {
            let ask = ask_step();
            let limit = Duration::from_secs(10);
            let one = async { tokio::time::timeout(limit, run.step(&ask, ())).await? };
            try_join_all([one]).await
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(1_i64).await.unwrap());
        let result = workflow.resume().answer("y", 5_i64).await.unwrap();
        assert_eq!(result.outputs::<Vec<i64>>(), [[5]]);
    }

    #[tokio::test]
    async fn test_gather_return_exceptions_does_not_expose_interruption() {
        let workflow = flow(|_: i64, run: RunContext| async move {
            let ask = ask_step();
            let results = join_all([run.step(&ask, ())]).await;
            Ok(results.iter().map(Result::is_ok).collect::<Vec<bool>>())
        });
        let workflow = workflow.build();
        is_paused(&workflow.run(1_i64).await.unwrap());
        let result = workflow.resume().answer("y", 5_i64).await.unwrap();
        assert_eq!(result.outputs::<Vec<bool>>(), [[true]]);
    }

    /// A step that runs already may still start a step inside, and it can handle a failure there.
    #[tokio::test]
    async fn test_handled_child_failure_during_settlement_does_not_replace_pause() {
        let open = Arc::new(Notify::new());
        let signal = Arc::clone(&open);
        let sibling = Step::new("sibling", move |(), run: RunContext| {
            let signal = Arc::clone(&signal);
            async move {
                signal.notified().await;
                assert!(run.step(&fails_later(), ()).await.is_err());
                run.step(&add_one(), 1).await
            }
        });
        let (workflow, storage) = stored(flow(move |_: i64, run: RunContext| {
            let sibling = sibling.clone();
            async move { tokio::try_join!(run.step(&ask_step(), ()), run.step(&sibling, ())).map(drop) }
        }));
        let run = workflow.run(1_i64).into_future();
        open.notify_one();
        is_paused(&soon(run).await.unwrap());
        let last = storage.latest("wf").await.unwrap().unwrap();
        let kept = last.state["_step_cache"].as_object().unwrap();
        assert_eq!(kept.values().collect::<Vec<_>>(), [2, 2]);
    }

    /// Steps in tasks of their own.
    fn in_tasks(other: Step<(), i64>) -> FunctionWorkflowBuilder {
        flow(move |_: i64, run: RunContext| {
            let steps = [ask_step(), other.clone()];
            async move {
                let mut tasks = JoinSet::new();
                for step in steps {
                    let run = run.clone();
                    tasks.spawn(async move { run.step(&step, ()).await });
                }
                let mut results = Vec::new();
                while let Some(result) = tasks.join_next().await {
                    results.push(result??);
                }
                results.sort_unstable();
                Ok(results)
            }
        })
    }

    #[tokio::test]
    async fn test_task_group_hitl_interrupt_is_handled() {
        let open = Arc::new(Notify::new());
        let (workflow, _) = stored(in_tasks(waits("sibling", &open)));
        let mut run = workflow.run(1_i64).into_future();
        let early = tokio::time::timeout(Duration::from_millis(20), &mut run).await;
        assert!(early.is_err(), "the run waits for the sibling");
        open.notify_one();
        is_paused(&soon(run).await.unwrap());
        let result = soon(workflow.resume().answer("y", 5_i64).into_future()).await;
        assert_eq!(result.unwrap().outputs::<Vec<i64>>(), [[1, 5]]);
    }

    #[tokio::test]
    async fn test_task_group_real_failure_excludes_internal_interrupt() {
        goes_boom(in_tasks(fails_later())).await;
    }
}

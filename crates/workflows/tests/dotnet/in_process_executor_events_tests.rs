//! .NET: `InProcessExecutorEventsTests.cs`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::JsonMap;
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};

use super::helpers::{done, storage};

/// How often an executor was asked to save and to restore.
#[derive(Clone, Default)]
struct Calls {
    saved: Arc<AtomicUsize>,
    restored: Arc<AtomicUsize>,
}

impl Calls {
    fn executor(&self, id: &str) -> Executor {
        let Self { saved, restored } = self.clone();
        let build = Executor::builder(id).on(|text: String, ctx: Context<String>| async move {
            if ctx.executor_id() == "start" {
                ctx.send(text);
            }
            Ok(())
        });
        let build = build.on_save(move || {
            saved.fetch_add(1, Ordering::Relaxed);
            std::future::ready(Ok(JsonMap::new()))
        });
        let build = build.on_restore(move |_| {
            restored.fetch_add(1, Ordering::Relaxed);
            std::future::ready(Ok(()))
        });
        build.build().unwrap()
    }

    fn count(&self) -> [usize; 2] {
        [&self.saved, &self.restored].map(|count| count.load(Ordering::Relaxed))
    }
}

fn two() -> ([Calls; 2], Workflow) {
    let calls = [Calls::default(), Calls::default()];
    let (start, end) = (calls[0].executor("start"), calls[1].executor("end"));
    let build = WorkflowBuilder::new(&start).name("two").edge(&start, &end);
    (calls, build.build().unwrap())
}

#[tokio::test]
async fn test_in_process_execution_invokes_checkpointing_event_iff_checkpointing_enabled_async() {
    let (calls, workflow) = two();
    done(workflow.run("message".to_owned())).await;
    assert_eq!(calls.map(|one| one.count()), [[0, 0]; 2]);

    let (calls, workflow) = two();
    let storage = storage();
    done(
        workflow
            .run("message".to_owned())
            .storage(Arc::clone(&storage)),
    )
    .await;
    let saved = storage.list("two").await.unwrap().len();
    // One for the input and one for each round.
    assert_eq!(saved, 3);
    assert_eq!(calls.map(|one| one.count()), [[saved, 0]; 2]);
}

#[tokio::test]
async fn test_in_process_execution_invokes_restored_event_iff_restoring_checkpoint_async() {
    let (calls, workflow) = two();
    let storage = storage();
    done(
        workflow
            .run("message".to_owned())
            .storage(Arc::clone(&storage)),
    )
    .await;
    assert_eq!(calls.map(|one| one.count()[1]), [0; 2]);
    let all = storage.list("two").await.unwrap();
    let after_first = all.iter().find(|one| one.iteration_count == 1).unwrap();

    let (calls, other) = two();
    let run = other.resume().checkpoint(after_first.checkpoint_id.clone());
    done(run.storage(storage)).await;
    // The second round is left, so there is one more checkpoint.
    assert_eq!(calls.map(|one| one.count()), [[1, 1]; 2]);
}

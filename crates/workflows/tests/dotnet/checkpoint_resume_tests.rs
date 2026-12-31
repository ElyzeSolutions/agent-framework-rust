//! .NET: `CheckpointResumeTests.cs`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use agent_framework_core::types::JsonMap;
use agent_framework_workflows::{Context, Executor, RunState, Workflow, WorkflowBuilder};

use super::helpers::{asking, done, failed, forward, rounds, storage};

/// Two executors. `restore` runs for each restore of one of them and says if it works.
fn probed(restore: impl Fn(&str) -> bool + Clone + Send + Sync + 'static) -> Workflow {
    let [source, sink] = ["source", "sink"].map(|id| {
        let restore = restore.clone();
        let build = Executor::builder(id).on(|text: String, ctx: Context<String>| async move {
            if ctx.executor_id() == "source" {
                ctx.send(text);
            }
            Ok(())
        });
        let build = build.on_save(|| std::future::ready(Ok(JsonMap::new())));
        let build = build.on_restore(move |_| {
            let works = restore(id);
            std::future::ready(if works { Ok(()) } else { Err("not now".into()) })
        });
        build.build().unwrap()
    });
    let build = WorkflowBuilder::new(&source).edge(&source, &sink);
    build.name("probed").build().unwrap()
}

#[tokio::test]
async fn checkpoint_restore_invokes_shared_callback_once_per_load_async() {
    let count = Arc::new(AtomicUsize::new(0));
    let restores = Arc::clone(&count);
    let workflow = probed(move |_| {
        restores.fetch_add(1, Ordering::Relaxed);
        true
    });
    let storage = storage();
    done(workflow.run("go".to_owned()).storage(Arc::clone(&storage))).await;
    let id = workflow.last_checkpoint_id().unwrap();
    for load in 1..=3 {
        let run = workflow.resume().checkpoint(id.clone());
        done(run.storage(Arc::clone(&storage))).await;
        assert_eq!(count.load(Ordering::Relaxed), 2 * load);
    }
}

#[tokio::test]
async fn checkpoint_restore_failed_publication_can_be_retried_async() {
    let broken = Arc::new(AtomicBool::new(true));
    let is_broken = Arc::clone(&broken);
    let workflow = probed(move |id| id == "source" || !is_broken.load(Ordering::Relaxed));
    let storage = storage();
    done(workflow.run("go".to_owned()).storage(Arc::clone(&storage))).await;
    let all = storage.list("probed").await.unwrap();
    let first = all.iter().find(|one| one.iteration_count == 1).unwrap();
    let load = || {
        let run = workflow.resume().checkpoint(first.checkpoint_id.clone());
        run.storage(Arc::clone(&storage))
    };
    let error = failed(load()).await;
    assert!(error.message().contains("sink"), "{error}");
    broken.store(false, Ordering::Relaxed);
    // The second round is still to do.
    assert_eq!(rounds(&done(load()).await), [2]);
}

/// Asks, and gives the id of the checkpoint with the open request.
async fn asked(
    workflow: &Workflow,
    storage: &Arc<dyn agent_framework_workflows::CheckpointStorage>,
) -> String {
    let run = workflow.run("Hello".to_owned());
    done(run.storage(Arc::clone(storage))).await;
    workflow.last_checkpoint_id().unwrap()
}

#[tokio::test]
async fn checkpoint_resume_with_pending_requests_run_status_is_pending_requests_async() {
    let storage = storage();
    let id = asked(&asking(), &storage).await;
    let workflow = asking();
    let result = done(workflow.resume().checkpoint(id).storage(storage)).await;
    let waits = RunState::IdleWithPendingRequests;
    assert_eq!(result.final_state(), Some(waits));
    assert_eq!(workflow.status(), waits);
}

#[tokio::test]
async fn checkpoint_restore_with_pending_requests_republishes_request_info_events_async() {
    let (workflow, storage) = (asking(), storage());
    let id = asked(&workflow, &storage).await;
    let result = done(workflow.resume().answer("asked", "World".to_owned())).await;
    assert_eq!(result.outputs::<String>(), ["Hello World"]);
    assert_eq!(result.final_state(), Some(RunState::Idle));

    let back = done(workflow.resume().checkpoint(id).storage(storage)).await;
    let ids: Vec<&str> = back.requests().iter().map(|one| &*one.request_id).collect();
    assert_eq!(ids, ["asked"]);
    let result = done(workflow.resume().answer("asked", "Again".to_owned())).await;
    assert_eq!(result.outputs::<String>(), ["Hello Again"]);
    assert_eq!(result.final_state(), Some(RunState::Idle));
}

#[tokio::test]
async fn checkpoint_restore_continues_step_number_from_checkpoint_async() {
    for in_new_workflow in [true, false] {
        let (workflow, storage) = (asking(), storage());
        let id = asked(&workflow, &storage).await;
        done(workflow.resume().answer("asked", "World".to_owned())).await;
        let workflow = if in_new_workflow { asking() } else { workflow };
        let run = workflow.resume().checkpoint(id).storage(storage);
        let result = done(run.answer("asked", "Again".to_owned())).await;
        assert_eq!(rounds(&result), [2]);
    }
}

/// `start` goes to `before` and to `asks`. The list goes out when `asks` has an answer.
fn barrier() -> Workflow {
    let start = forward("start");
    let before = Executor::function("before", |_: String, ctx: Context<String>| async move {
        ctx.send("before".to_owned());
        Ok(())
    });
    let before = before.unwrap();
    let build = Executor::builder("asks").on(|text: String, ctx: Context| async move {
        ctx.ask_with_id::<_, String>("asked", text);
        Ok(())
    });
    let build = build.on_answer(
        |_: String, answer: String, ctx: Context<String>| async move {
            ctx.send(answer);
            Ok(())
        },
    );
    let asks = build.build().unwrap();
    let join = |mut parts: Vec<String>, ctx: Context<(), String>| async move {
        parts.sort_unstable();
        ctx.output(parts.join("|"));
        Ok(())
    };
    let build = WorkflowBuilder::new(&start)
        .name("barrier")
        .fan_out(&start, [&before, &asks])
        .fan_in([&before, &asks], Executor::function("join", join).unwrap());
    build.build().unwrap()
}

#[tokio::test]
async fn checkpoint_resume_fan_in_barrier_checkpoint_can_be_resumed_twice_async() {
    let storage = storage();
    let id = asked(&barrier(), &storage).await;
    for _ in 0..2 {
        let run = barrier().resume().checkpoint(id.clone());
        let run = run.storage(Arc::clone(&storage));
        let result = done(run.answer("asked", "after".to_owned())).await;
        assert_eq!(result.outputs::<String>(), ["after|before"]);
    }
}

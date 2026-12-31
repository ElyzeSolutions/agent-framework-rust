//! A restore that fails changes nothing, or says what it changed.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, InMemoryCheckpointStorage, Memory, SubWorkflow,
    Workflow, WorkflowBuilder, WorkflowCheckpoint,
};
use serde_json::{Value, json};

/// Counts its runs and asks. The answer gives the count, and what the shared state has.
fn asks(count: &Memory<i64>) -> Executor {
    let (runs, seen) = (count.clone(), count.clone());
    let build = Executor::builder("asks").on(move |word: String, ctx: Context<String>| {
        runs.with(|runs| *runs += 1);
        async move {
            ctx.set_state("word", word)?;
            ctx.ask_with_id::<_, bool>("sure", "Are you sure?".to_owned());
            Ok(())
        }
    });
    let build = build.on_answer(move |_: String, yes: bool, ctx: Context<String, Value>| {
        let runs = seen.get();
        async move {
            let word: Option<String> = ctx.get_state("word")?;
            ctx.output(json!([yes, runs, word]));
            Ok(())
        }
    });
    build.keep("count", count).build().unwrap()
}

/// It has a state of its own and refuses a bad one, after it took a part of it.
fn strict(taken: &Memory<Value>) -> Executor {
    let (save, restore) = (taken.clone(), taken.clone());
    Executor::builder("strict")
        .on(|_: String, _: Context| async { Ok(()) })
        .on_save(move || {
            let value = save.get();
            async move { Ok(JsonMap::from_iter([("value".to_owned(), value)])) }
        })
        .on_restore(move |mut values| {
            let value = values.remove("value").unwrap_or_default();
            let is_bad = value == json!("bad");
            restore.set(value);
            async move {
                if is_bad {
                    return Err("this state is bad".into());
                }
                Ok(())
            }
        })
        .build()
        .unwrap()
}

struct Parts {
    workflow: Workflow,
    count: Memory<i64>,
    strict: Memory<Value>,
}

fn parts() -> Parts {
    let (count, value) = (Memory::new(0), Memory::new(json!("good")));
    let (asks, strict) = (asks(&count), strict(&value));
    let build = WorkflowBuilder::new(&asks).edge(&asks, &strict);
    Parts {
        workflow: build.build().unwrap(),
        count,
        strict: value,
    }
}

/// Restores a checkpoint with this state in it.
async fn restore(workflow: &Workflow, state: Value) -> Result<(), Error> {
    let mut saved = WorkflowCheckpoint::new(workflow.name(), workflow.signature_hash());
    saved.state = serde_json::from_value(state).unwrap();
    saved.iteration_count = 7;
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let id = storage.save(&saved).await.unwrap();
    let run = workflow.resume().checkpoint(id).storage(storage);
    run.await.map(drop)
}

#[tokio::test]
async fn a_failed_restore_changes_nothing() {
    let bad = [
        json!({ "asks": { "count": 40 }, "strict": { "value": "bad" } }),
        json!({ "asks": { "count": 40 }, "strict": "no object" }),
        json!({ "asks": { "count": 40 }, "unknown": {} }),
        json!({ "asks": { "count": "no number" } }),
    ];
    for executors in bad {
        let parts = parts();
        let workflow = &parts.workflow;
        workflow.run("old".to_owned()).await.unwrap();
        let state = json!({ "word": "new", "_executor_state": executors, "_edge_state": {} });
        let error = restore(workflow, state).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint, "{error}");
        assert_eq!(parts.count.get(), 1, "{executors}");
        assert_eq!(parts.strict.get(), json!("good"), "{executors}");
        assert_eq!(workflow.last_checkpoint_id(), None);

        let result = workflow.resume().answer("sure", true).await.unwrap();
        let wanted = json!([true, 1, "old"]);
        assert_eq!(result.outputs::<Value>(), [wanted], "{executors}");
    }
}

/// An executor that cannot save its state has no way back. The error names it.
#[tokio::test]
async fn a_failed_restore_names_the_executors_with_a_new_state() {
    let is_broken = Arc::new(AtomicBool::new(true));
    let broken = Arc::clone(&is_broken);
    let lost = Executor::builder("lost")
        .on(|_: String, ctx: Context<String>| async move {
            ctx.ask_with_id::<_, bool>("sure", "Are you sure?".to_owned());
            Ok(())
        })
        .on_save(move || {
            let is_broken = broken.load(Ordering::SeqCst);
            async move {
                if is_broken {
                    return Err("the state cannot be read".into());
                }
                Ok(JsonMap::new())
            }
        })
        .on_restore(|_| async { Ok(()) })
        .build()
        .unwrap();
    let value = Memory::new(json!("good"));
    let workflow = WorkflowBuilder::new(&lost).edge(&lost, strict(&value));
    let workflow = workflow.build().unwrap();
    workflow.run("old".to_owned()).await.unwrap();
    let state = json!({ "_executor_state": { "lost": {}, "strict": { "value": "bad" } } });

    let error = restore(&workflow, state.clone()).await.unwrap_err();
    assert!(error.message().contains("lost"), "{error}");
    assert_eq!(value.get(), json!("good"));
    assert_eq!(workflow.open_requests().len(), 1);

    is_broken.store(false, Ordering::SeqCst);
    let error = restore(&workflow, state).await.unwrap_err();
    assert!(!error.message().contains("lost"), "{error}");
}

/// The state of a workflow inside comes back too, with its open question.
#[tokio::test]
async fn a_failed_restore_puts_an_inner_workflow_back() {
    let inner = parts();
    let sub = SubWorkflow::new("inner", &inner.workflow)
        .direct_output()
        .propagate_requests();
    let value = Memory::new(json!("good"));
    let sub = sub.build().unwrap();
    let start = Executor::function("start", |word: String, ctx: Context<String>| async move {
        ctx.send_to("inner", word);
        Ok(())
    });
    let start = start.unwrap();
    let outer = WorkflowBuilder::new(&start).fan_out(&start, [&sub, &strict(&value)]);
    let outer = outer.build().unwrap();
    outer.run("old".to_owned()).await.unwrap();
    assert_eq!(outer.open_requests().len(), 1);

    let hash = inner.workflow.signature_hash();
    let mut other = WorkflowCheckpoint::new(inner.workflow.name(), hash);
    other.state = serde_json::from_value(json!({
        "word": "new",
        "_executor_state": { "asks": { "count": 40 } },
    }))
    .unwrap();
    let state = json!({ "_executor_state": {
        "inner": { "sub_workflow_checkpoint": other },
        "strict": { "value": "bad" },
    }});
    restore(&outer, state).await.unwrap_err();
    assert_eq!(inner.count.get(), 1);

    let result = outer.resume().answer("sure", true).await.unwrap();
    assert_eq!(result.outputs::<Value>(), [json!([true, 1, "old"])]);
}

/// A new workflow has nothing to save. The error says which executor has a part of the bad state now, and a memory goes back.
#[tokio::test]
async fn a_failed_restore_of_a_new_workflow_names_the_executor() {
    let parts = parts();
    let executors = json!({ "asks": { "count": 40 }, "strict": { "value": "bad" } });
    let state = json!({ "_executor_state": executors });
    let error = restore(&parts.workflow, state).await.unwrap_err();
    let text = "everything else is as it was before: strict";
    assert!(error.message().ends_with(text), "{error}");
    assert_eq!(parts.count.get(), 0);
}

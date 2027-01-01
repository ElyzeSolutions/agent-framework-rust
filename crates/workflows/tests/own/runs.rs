//! Answers, taken back requests and checkpoints of a graph.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    CheckpointStorage, Context, DataValue, Executor, FileCheckpointStorage, FunctionWorkflow,
    InMemoryCheckpointStorage, RunContext, RunState, Step, Workflow, WorkflowBuilder,
    WorkflowCheckpoint, WorkflowEvent,
};
use serde_json::{Value, json};
use tokio::sync::Notify;

/// Asks two questions, and gives each answer and each request that is taken back as an output.
fn two_questions() -> Workflow {
    let build = Executor::builder("asker").on(|_: String, ctx: Context<(), String>| async move {
        ctx.ask_with_id::<_, String>("a", "first?".to_owned());
        ctx.ask_with_id::<_, String>("b", "second?".to_owned());
        Ok(())
    });
    let build = build.on_answer(
        |question: String, answer: String, ctx: Context<(), String>| async move {
            ctx.output(format!("{question} {answer}"));
            Ok(())
        },
    );
    let build = build.on_cancel(|request, ctx| async move {
        ctx.output(DataValue::new(format!("{} is gone", request.request_id)));
        Ok(())
    });
    WorkflowBuilder::new(build.build().unwrap())
        .build()
        .unwrap()
}

/// A person can correct the answer before the run starts. The handler gets only the last one.
#[tokio::test]
async fn the_last_answer_counts() {
    let workflow = two_questions();
    workflow.run("go".to_owned()).await.unwrap();
    let run = workflow.resume().answer("a", "no".to_owned());
    let result = run.answer("a", "yes".to_owned()).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["first? yes"]);
    assert_eq!(workflow.open_requests().len(), 1);
}

/// One run cannot answer a request and take it back. It is refused before anything changes.
#[tokio::test]
async fn an_answer_to_a_request_that_goes_is_refused() {
    let workflow = two_questions();
    workflow.run("go".to_owned()).await.unwrap();
    let run = workflow.resume().answer("a", "yes".to_owned());
    let error = run.cancel(["a", "b"]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    assert_eq!(workflow.open_requests().len(), 2);

    let run = workflow.resume().answer("a", "yes".to_owned());
    let result = run.cancel(["b"]).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["b is gone", "first? yes"]);
    assert_eq!(workflow.status(), RunState::Idle);
}

/// A wrong answer next to a taken back request changes nothing, also after a checkpoint is read.
#[tokio::test]
async fn a_wrong_answer_takes_no_request_back() {
    let storage = InMemoryCheckpointStorage::new();
    let shared = || Arc::new(storage.clone());
    let workflow = two_questions();
    let run = workflow.run("go".to_owned()).storage(shared());
    run.await.unwrap();
    let saved = storage.latest(workflow.name()).await.unwrap().unwrap();
    let run = workflow.resume().storage(shared());
    let run = run.checkpoint(&saved.checkpoint_id);
    let run = run.answer("a", 5_i64).cancel(["b"]);
    run.await.unwrap_err();
    assert_eq!(workflow.open_requests().len(), 2);
}

/// Asks three questions. The end of "b" has to wait for a word of the test, and it can fail. Each end is counted in the state.
fn three_questions(ends: Arc<Notify>) -> Workflow {
    let tries = Arc::new(AtomicU32::new(0));
    let build = Executor::builder("asker").on(|_: String, ctx: Context<(), String>| async move {
        for id in ["a", "b", "c"] {
            ctx.ask_with_id::<_, String>(id, "what?".to_owned());
        }
        Ok(())
    });
    let build = build.on_cancel(move |request, ctx| {
        let (ends, tries) = (Arc::clone(&ends), Arc::clone(&tries));
        async move {
            let count: u32 = ctx.get_state("ends")?.unwrap_or_default();
            ctx.set_state("ends", count + 1)?;
            if request.request_id == "b" {
                ends.notified().await;
                if tries.fetch_add(1, Ordering::SeqCst) == 0 {
                    return Err("offline".into());
                }
            }
            ctx.output(DataValue::new(format!("{} is gone", request.request_id)));
            Ok(())
        }
    });
    WorkflowBuilder::new(build.build().unwrap())
        .build()
        .unwrap()
}

fn open_ids(workflow: &Workflow) -> Vec<String> {
    let open = workflow.open_requests().into_iter();
    open.map(|one| one.request_id).collect()
}

/// An executor that did not hear of the end of its request still waits for the answer. So the request is open, in the workflow and in
/// its checkpoint, and a later run can take it back.
#[tokio::test]
async fn a_request_whose_end_fails_stays_open() {
    let storage = InMemoryCheckpointStorage::new();
    let ends = Arc::new(Notify::new());
    let workflow = three_questions(Arc::clone(&ends));
    let run = workflow.run("go".to_owned());
    run.storage(Arc::new(storage.clone())).await.unwrap();
    assert_eq!(open_ids(&workflow), ["a", "b", "c"]);

    // The caller goes away while "b" works.
    let mut dropped = Box::pin(workflow.resume().cancel(["a", "b"]).into_future());
    let wait = tokio::time::timeout(Duration::from_millis(20), &mut dropped);
    assert!(wait.await.is_err());
    drop(dropped);
    assert_eq!(open_ids(&workflow), ["b", "c"]);

    ends.notify_one();
    let run = workflow.resume().cancel(["b", "c"]);
    let error = run.storage(Arc::new(storage.clone())).await.unwrap_err();
    assert!(error.to_string().contains("offline"), "{error}");
    assert_eq!(open_ids(&workflow), ["b", "c"]);

    ends.notify_one();
    let run = workflow.resume().cancel(["c", "b"]);
    let result = in_time(run.storage(Arc::new(storage.clone()))).await;
    let result = result.unwrap();
    assert_eq!(result.outputs::<String>(), ["b is gone", "c is gone"]);
    assert_eq!(open_ids(&workflow), [""; 0]);
    let saved = storage.latest(workflow.name()).await.unwrap().unwrap();
    // Each request ended one time. The failed tries left nothing.
    assert_eq!(saved.state["ends"], 3);
}

/// The first request ended, and the next one failed. The checkpoint has both facts.
#[tokio::test]
async fn a_checkpoint_has_the_requests_that_ended_before_an_error() {
    let storage = InMemoryCheckpointStorage::new();
    let ends = Arc::new(Notify::new());
    let workflow = three_questions(Arc::clone(&ends));
    let run = workflow.run("go".to_owned());
    run.storage(Arc::new(storage.clone())).await.unwrap();
    ends.notify_one();
    let run = workflow.resume().cancel(["a", "b", "c"]);
    let run = run.storage(Arc::new(storage.clone()));
    run.await.unwrap_err();
    assert_eq!(open_ids(&workflow), ["b", "c"]);
    let saved = storage.latest(workflow.name()).await.unwrap().unwrap();
    let mut open: Vec<_> = saved.pending_request_info_events.keys().collect();
    open.sort();
    assert_eq!(open, ["b", "c"]);
    assert_eq!(saved.state["ends"], 1);
}

/// A host tries an answer to a question of a checkpoint, before a run restores it. The rule of the executor counts there too.
#[tokio::test]
async fn a_rule_counts_before_the_restore() {
    let make = || {
        let build = Executor::builder("asker").on(|_: String, ctx: Context| async move {
            ctx.ask_with_id::<_, i64>("a", "how many?".to_owned());
            Ok(())
        });
        let build = build.check_answers(|_, answer| {
            if answer.get::<i64>().is_some_and(|number| number > 0) {
                return Ok(());
            }
            Err(Error::new(ErrorKind::InvalidValue, "too small"))
        });
        let build = WorkflowBuilder::new(build.build().unwrap());
        build.name("count").build().unwrap()
    };
    let first = make();
    first.run("go".to_owned()).await.unwrap();
    let request = first.open_requests().remove(0);
    for workflow in [first, make()] {
        workflow
            .try_answer(&request, &DataValue::new(1_i64))
            .unwrap();
        let error = workflow.try_answer(&request, &DataValue::new(0_i64));
        assert_eq!(error.unwrap_err().message(), "too small");
    }
}

fn nested(levels: usize) -> Value {
    (0..levels).fold(json!("[{\"\\"), |inner, _| json!([inner]))
}

/// What a storage accepts, it can read again. A value that is too deep for the reader is refused at once.
#[tokio::test]
async fn a_storage_refuses_what_nobody_can_read() {
    let folder = tempfile::tempdir().unwrap();
    let storages: [Box<dyn CheckpointStorage>; 2] = [
        Box::new(InMemoryCheckpointStorage::new()),
        Box::new(FileCheckpointStorage::new(folder.path()).unwrap()),
    ];
    for storage in storages {
        let mut checkpoint = WorkflowCheckpoint::new("deep", "graph");
        checkpoint.state.insert("value".to_owned(), nested(125));
        let id = storage.save(&checkpoint).await.unwrap();
        let loaded = storage.load(&id).await.unwrap();
        assert_eq!(loaded.state, checkpoint.state);

        checkpoint.state.insert("value".to_owned(), nested(126));
        let error = storage.save(&checkpoint).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint, "{error}");
        let kept = storage.load(&id).await.unwrap();
        assert_eq!(kept.state["value"], nested(125));
    }
}

/// The search for results of another version looks only at the start of the run, so many steps stay cheap.
#[tokio::test]
async fn many_steps_take_linear_time() {
    let workflow = FunctionWorkflow::builder("many", |count: i64, run: RunContext| async move {
        let step = Step::new("one", |number: i64, _| async move { Ok(number) });
        let mut sum = 0;
        for number in 0..count {
            sum += run.step(&step, number).await?;
        }
        Ok(sum)
    });
    let run = workflow.build().run(20_000_i64);
    let limit = Duration::from_secs(60);
    let result = tokio::time::timeout(limit, run).await.unwrap().unwrap();
    assert_eq!(result.outputs::<i64>(), [199_990_000]);
}

/// The log of a program often has the `Debug` text of an event or a checkpoint. It has no word of the conversation in it.
#[tokio::test]
async fn debug_shows_no_value() {
    let storage = InMemoryCheckpointStorage::new();
    let workflow = two_questions();
    let run = workflow.run("private-1".to_owned());
    let result = run.storage(Arc::new(storage.clone())).await.unwrap();
    let mut saved = storage.latest(workflow.name()).await.unwrap().unwrap();
    saved.state.insert("note".to_owned(), json!("private-2"));
    saved.metadata.insert("who".to_owned(), json!("private-3"));
    let shown = format!("{result:?} {saved:?} {storage:?}");
    assert!(!shown.contains("private"), "{shown}");
    assert!(!shown.contains("first?"), "{shown}");
    assert!(shown.contains("note"), "{shown}");
}

/// A storage gives back each number as it was, also the ones that are hard to write with digits.
#[tokio::test]
async fn a_storage_gives_numbers_back_unchanged() {
    let folder = tempfile::tempdir().unwrap();
    let storages: [Box<dyn CheckpointStorage>; 2] = [
        Box::new(InMemoryCheckpointStorage::new()),
        Box::new(FileCheckpointStorage::new(folder.path()).unwrap()),
    ];
    // Different bits for each number, without a random source: the same test in each run.
    let mut bits = 0x9e37_79b9_7f4a_7c15_u64;
    let mut numbers = vec![json!(u64::MAX), json!(i64::MIN), json!(-0.0), json!(5e-324)];
    for _ in 0..2000 {
        bits ^= bits << 13;
        bits ^= bits >> 7;
        bits ^= bits << 17;
        let number = f64::from_bits(bits);
        numbers.extend(number.is_finite().then(|| json!(number)));
    }
    for storage in storages {
        let mut checkpoint = WorkflowCheckpoint::new("numbers", "graph");
        let saved = Value::from(numbers.clone());
        checkpoint.state.insert("numbers".to_owned(), saved);
        let id = storage.save(&checkpoint).await.unwrap();
        let loaded = storage.load(&id).await.unwrap();
        assert_eq!(loaded.state, checkpoint.state);
    }
}

/// An agent waits until the reader has each part of its answer. It also speaks after a request was taken back, and the first step of the
/// workflow comes only after that. So these parts must reach the reader before any step.
#[tokio::test]
async fn a_handler_can_wait_for_the_reader_while_a_request_is_taken_back() {
    let build = Executor::builder("asker").on(|_: String, ctx: Context<(), String>| async move {
        ctx.ask_with_id::<_, String>("a", "first?".to_owned());
        Ok(())
    });
    let build = build.on_cancel(|_, ctx| async move {
        for part in ["one", "two"] {
            ctx.output(DataValue::new(part.to_owned()));
            ctx.flush().await;
        }
        Ok(())
    });
    let workflow = WorkflowBuilder::new(build.build().unwrap())
        .build()
        .unwrap();
    workflow.run("go".to_owned()).await.unwrap();
    let stream = workflow.resume().cancel(["a"]).stream();
    let result = in_time(stream.finish()).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["one", "two"]);
}

/// The reader went away between two steps. The message for the next step still waits, so a new message has no place, until the host says
/// that nobody wants the old one.
#[tokio::test]
async fn the_rest_of_a_dropped_run_can_be_forgotten() {
    let first = Executor::function("first", |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    });
    let last = Executor::function(
        "last",
        |text: String, ctx: Context<(), String>| async move {
            ctx.output(text);
            Ok(())
        },
    );
    let (first, last) = (first.unwrap(), last.unwrap());
    let workflow = WorkflowBuilder::new(&first).edge(&first, &last).build();
    let workflow = workflow.unwrap();
    let mut stream = workflow.run("old".to_owned()).stream();
    let until_the_first_step_ends = async {
        while let Some(event) = stream.next().await {
            let event = event.unwrap();
            if matches!(event, WorkflowEvent::SuperstepCompleted { iteration: 1 }) {
                return;
            }
        }
        panic!("the first step has no end");
    };
    in_time(until_the_first_step_ends).await;
    assert_eq!(
        workflow.forget_messages().unwrap_err().kind(),
        ErrorKind::Workflow
    );
    drop(stream);
    let error = workflow.run("new".to_owned()).await.unwrap_err();
    assert!(error.message().contains("in-flight"), "{error}");
    workflow.forget_messages().unwrap();
    let result = in_time(workflow.run("new".to_owned())).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["new"]);
}

/// A host can ask before a run whether an answer fits. The question stays open.
#[tokio::test]
async fn an_answer_can_be_tried() {
    let workflow = two_questions();
    workflow.run("go".to_owned()).await.unwrap();
    let open = workflow.open_requests();
    let good = DataValue::new("yes".to_owned());
    let bad = DataValue::new(7_i64);
    assert!(
        open.iter()
            .all(|one| workflow.try_answer(one, &good).is_ok())
    );
    let error = workflow.try_answer(&open[0], &bad).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(workflow.open_requests().len(), 2);
}

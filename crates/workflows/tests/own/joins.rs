//! What a join holds when a run stops, fails or comes back from a checkpoint.

use std::sync::{Arc, Mutex};

use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, InMemoryCheckpointStorage, Workflow,
    WorkflowBuilder, WorkflowCheckpoint,
};
use serde_json::{Value, json};
use tokio::sync::Notify;

type Batches = Arc<Mutex<Vec<Vec<String>>>>;

/// Writes down each list that the join gives.
fn collector() -> (Executor, Batches) {
    let batches = Batches::default();
    let seen = Arc::clone(&batches);
    let handler = move |batch: Vec<String>, _: Context| {
        seen.lock().unwrap().push(batch);
        async { Ok(()) }
    };
    (Executor::function("target", handler).unwrap(), batches)
}

fn taken(batches: &Batches) -> Vec<Vec<String>> {
    std::mem::take(&mut *batches.lock().unwrap())
}

/// Sends its id with each of the numbers.
fn sends(id: &'static str, numbers: &'static [u8]) -> Executor {
    let handler = move |_: String, ctx: Context<String>| async move {
        for number in numbers {
            ctx.send(format!("{id}{number}"));
        }
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

/// `z` sends two messages and `a` sends one. The one of `z` come first, but `a` is the first name.
fn uneven() -> (Workflow, Batches) {
    let start = sends("start", &[1]);
    let (z, a) = (sends("z", &[1, 2]), sends("a", &[1]));
    let (target, batches) = collector();
    let build = WorkflowBuilder::new(&start)
        .name("uneven")
        .fan_out(&start, [&z, &a])
        .fan_in([&z, &a], &target);
    (build.build().unwrap(), batches)
}

/// The checkpoint of [`uneven`] with the three messages in flight, and the lists of the run that did not stop.
async fn in_flight() -> (WorkflowCheckpoint, Vec<Vec<String>>) {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let (workflow, batches) = uneven();
    let run = workflow.run("go".to_owned());
    let store = Arc::<InMemoryCheckpointStorage>::clone(&storage);
    run.storage(store).await.unwrap();
    let all = storage.list("uneven").await.unwrap();
    let saved = all.into_iter().find(|one| one.messages.len() == 2);
    (saved.unwrap(), taken(&batches))
}

/// Goes on from the checkpoint in a new workflow and gives the lists of the join, and what it still holds.
async fn go_on(checkpoint: &WorkflowCheckpoint) -> (Vec<Vec<String>>, Option<Value>) {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let id = storage.save(checkpoint).await.unwrap();
    let (workflow, batches) = uneven();
    let run = workflow.resume().checkpoint(id);
    let store = Arc::<InMemoryCheckpointStorage>::clone(&storage);
    run.storage(store).await.unwrap();
    let last = storage.load(&workflow.last_checkpoint_id().unwrap()).await;
    let held = last.unwrap().state.remove("_edge_state");
    (taken(&batches), held)
}

#[tokio::test]
async fn a_restored_run_joins_as_the_run_without_a_stop() {
    let (checkpoint, live) = in_flight().await;
    assert_eq!(live, [["z1", "z2", "a1"]]);
    // Another program can sort the names of an object, so the text of the checkpoint goes through a sorted form too.
    let sorted: Value = serde_json::to_value(&checkpoint).unwrap();
    let sorted: WorkflowCheckpoint = serde_json::from_value(sorted).unwrap();
    for checkpoint in [checkpoint, sorted] {
        assert_eq!(go_on(&checkpoint).await, (live.clone(), None));
    }
}

/// An old checkpoint does not know the order, and a damaged one can say anything. No message is lost, and none comes twice.
#[tokio::test]
async fn a_checkpoint_without_a_good_order_still_has_all_messages() {
    let (checkpoint, _) = in_flight().await;
    let names: Vec<String> = checkpoint.metadata.keys().cloned().collect();
    let [name] = names.as_slice() else {
        panic!("one fact is the order of the sources: {names:?}");
    };
    let orders = [
        None,
        Some(json!("z")),
        Some(json!([])),
        Some(json!(["a", "nobody", "a", 7])),
        Some(json!(["z", "z"])),
    ];
    for order in orders {
        let mut checkpoint = checkpoint.clone();
        checkpoint.metadata.remove(name);
        if let Some(order) = &order {
            checkpoint.metadata.insert(name.clone(), order.clone());
        }
        let (lists, held) = go_on(&checkpoint).await;
        let mut all = lists.concat();
        let held = held.map_or_default(|held| held.to_string());
        all.extend(held.contains("\"z2\"").then(|| "z2".to_owned()));
        all.sort_unstable();
        assert_eq!(all, ["a1", "z1", "z2"], "{order:?}");
    }
}

/// The word of the input says who gets it: `a` and `b` are the sources of the join. What `side` does then fails or hangs.
struct Parts {
    workflow: Workflow,
    batches: Batches,
    hangs: Arc<Notify>,
}

/// - `a…` and `b…`: only this source gets the word.
/// - `fail…`: `a` gets it, and another executor fails in the round in which the join takes it.
/// - `late…`: `a` gets it, and another executor fails one round later.
/// - `hang…`: as `fail`, but the other executor never ends.
fn parts() -> Parts {
    let start = Executor::function("start", |word: String, ctx: Context<String>| async move {
        if word.starts_with('b') {
            ctx.send_to("b", word);
            return Ok(());
        }
        ctx.send_to("a", word.clone());
        if !word.starts_with('a') {
            ctx.send_to("side", word);
        }
        Ok(())
    });
    let start = start.unwrap();
    let pass = |id: &str| {
        let handler = |word: String, ctx: Context<String>| async move {
            ctx.send(word);
            Ok(())
        };
        Executor::function(id, handler).unwrap()
    };
    let (a, b, side) = (pass("a"), pass("b"), pass("side"));
    let hangs = Arc::new(Notify::new());
    let started = Arc::clone(&hangs);
    let bad = move |word: String, ctx: Context<String>| {
        let started = Arc::clone(&started);
        async move {
            // The join has its message when the work goes on here.
            tokio::task::yield_now().await;
            match word.get(..4) {
                Some("fail") => Err("offline".into()),
                Some("hang") => {
                    started.notify_one();
                    std::future::pending().await
                }
                _ => {
                    ctx.send(word);
                    Ok(())
                }
            }
        }
    };
    let bad = Executor::function("bad", bad).unwrap();
    let late = Executor::function("late", |_: String, _: Context| async {
        Err("offline".into())
    });
    let (target, batches) = collector();
    let build = WorkflowBuilder::new(&start)
        .edge(&start, &a)
        .edge(&start, &b)
        .edge(&start, &side)
        .fan_in([&a, &b], &target)
        .edge(&side, &bad)
        .edge(&bad, late.unwrap());
    Parts {
        workflow: build.build().unwrap(),
        batches,
        hangs,
    }
}

impl Parts {
    async fn run(&self, word: &str) -> bool {
        self.workflow.run(word.to_owned()).await.is_ok()
    }
}

#[tokio::test]
async fn a_failed_run_leaves_no_message_in_a_join() {
    for word in ["fail", "late"] {
        let parts = parts();
        assert!(!parts.run(word).await);
        assert!(parts.run("b1").await);
        assert_eq!(taken(&parts.batches), Vec::<Vec<String>>::new(), "{word}");
        assert!(parts.run("a2").await);
        assert_eq!(taken(&parts.batches), [["a2", "b1"]], "{word}");
    }
}

#[tokio::test]
async fn a_dropped_round_leaves_no_message_in_a_join() {
    let parts = parts();
    let mut stream = parts.workflow.run("hang".to_owned()).stream();
    let read = async { while stream.next().await.is_some() {} };
    tokio::select! {
        () = read => panic!("the run hangs"),
        () = in_time(parts.hangs.notified()) => {}
    }
    drop(stream);
    assert!(parts.run("b1").await);
    assert_eq!(taken(&parts.batches), Vec::<Vec<String>>::new());
}

/// A good run can leave a message for the next one. A run that fails in between does not take it away.
#[tokio::test]
async fn a_failed_run_keeps_what_a_good_run_left_in_a_join() {
    for word in ["fail", "late"] {
        let parts = parts();
        assert!(parts.run("a1").await);
        assert!(!parts.run(word).await);
        assert!(parts.run("b1").await);
        assert_eq!(taken(&parts.batches), [["a1", "b1"]], "{word}");
    }
}

/// The checkpoint is in the middle of a run that then fails. Only another restore brings its messages back.
#[tokio::test]
async fn a_failed_run_of_a_checkpoint_leaves_no_message_in_a_join() {
    let parts = parts();
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let store = || Arc::<InMemoryCheckpointStorage>::clone(&storage);
    let run = parts.workflow.run("late".to_owned()).storage(store());
    run.await.unwrap_err();
    let last = parts.workflow.last_checkpoint_id().unwrap();
    let saved = storage.load(&last).await.unwrap();
    assert!(saved.state.contains_key("_edge_state"), "{saved:?}");

    let run = parts.workflow.resume().checkpoint(last).storage(store());
    run.await.unwrap_err();
    assert!(parts.run("b1").await);
    assert_eq!(taken(&parts.batches), Vec::<Vec<String>>::new());
}

/// The checkpoint has a message of an earlier good run and one of the run that then fails. In another process the failure brings back
/// the same as without the restore.
#[tokio::test]
async fn a_failed_run_of_a_checkpoint_keeps_what_a_good_run_left_in_a_join() {
    let first = parts();
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let store = || Arc::<InMemoryCheckpointStorage>::clone(&storage);
    assert!(first.run("a1").await);
    let run = first.workflow.run("late".to_owned()).storage(store());
    run.await.unwrap_err();
    let name = first.workflow.name().to_owned();
    let all = storage.list(&name).await.unwrap();
    assert!(all.len() > 1, "{all:?}");
    for checkpoint in all {
        let other = parts();
        let run = other.workflow.resume().checkpoint(checkpoint.checkpoint_id);
        run.storage(store()).await.unwrap_err();
        assert!(other.run("b1").await);
        assert_eq!(taken(&other.batches), [["a1", "b1"]]);
    }
    assert!(first.run("b1").await);
    assert_eq!(taken(&first.batches), [["a1", "b1"]]);
}

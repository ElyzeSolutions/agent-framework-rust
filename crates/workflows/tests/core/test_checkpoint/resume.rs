//! Checkpoints of real runs, and a run from each of them.

use std::sync::Arc;

use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, InMemoryCheckpointStorage, RunState, Workflow,
    WorkflowBuilder, WorkflowCheckpoint, internal_source,
};

use crate::helpers::{named, read, shared};

type Storage = Arc<InMemoryCheckpointStorage>;

/// Adds a word and sends the text on.
fn step(id: &str, word: &'static str, target: &'static str) -> Executor {
    let handler = move |text: String, ctx: Context<String>| async move {
        ctx.send_to(target, text + word);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

fn finish() -> Executor {
    let handler = |text: String, ctx: Context<(), String>| async move {
        ctx.output(text + "-done");
        Ok(())
    };
    Executor::function("finish", handler).unwrap()
}

/// Three executors in a line, always the same workflow.
fn line(storage: &Storage) -> Workflow {
    let start = step("start", "-start", "middle");
    let middle = step("middle", "-middle", "finish");
    let build = WorkflowBuilder::new(&start)
        .name("line")
        .max_iterations(10)
        .checkpoints(shared(storage));
    let build = build.edge(&start, &middle).edge(&middle, finish());
    build.build().unwrap()
}

/// The checkpoints that are not in `known`, in the order of their rounds.
async fn new_ones(
    storage: &Storage,
    name: &str,
    known: &[WorkflowCheckpoint],
) -> Vec<WorkflowCheckpoint> {
    let is_known = |one: &WorkflowCheckpoint| {
        let mut known = known.iter();
        known.any(|old| old.checkpoint_id == one.checkpoint_id)
    };
    let mut all = storage.list(name).await.unwrap();
    all.retain(|one| !is_known(one));
    all.sort_by_key(|one| one.iteration_count);
    all
}

/// Each checkpoint names the one before it.
fn is_chain(first: Option<&str>, all: &[WorkflowCheckpoint]) {
    let mut previous = first;
    for one in all {
        assert_eq!(one.previous_checkpoint_id.as_deref(), previous);
        previous = Some(&one.checkpoint_id);
    }
}

#[tokio::test]
async fn test_workflow_checkpoint_chaining_via_previous_checkpoint_id() {
    let storage = Storage::default();
    line(&storage).run("hello".to_owned()).await.unwrap();
    let all = new_ones(&storage, "line", &[]).await;
    assert!(all.len() >= 2);
    is_chain(None, &all);
}

#[tokio::test]
async fn test_workflow_checkpoint_ancestry_preserved_after_resume() {
    let storage = Storage::default();
    line(&storage).run("hello".to_owned()).await.unwrap();
    let first = new_ones(&storage, "line", &[]).await;
    let from = &first[first.len() / 2].checkpoint_id;
    let run = line(&storage).resume().checkpoint(from);
    run.await.unwrap();
    let second = new_ones(&storage, "line", &first).await;
    assert_ne!(second.len(), 0);
    is_chain(Some(from), &second);
}

#[tokio::test]
async fn test_workflow_entry_checkpoint_records_input_and_replays() {
    let storage = Storage::default();
    line(&storage).run("hello".to_owned()).await.unwrap();
    let entry = &new_ones(&storage, "line", &[]).await[0];
    assert_eq!(entry.iteration_count, 0);
    let input = &entry.messages[&internal_source("start")];
    let text = input[0].data.get::<String>();
    assert_eq!(text.as_deref(), Some("hello"));
    let run = line(&storage).resume().checkpoint(&entry.checkpoint_id);
    let outputs = run.await.unwrap().outputs::<String>();
    assert_eq!(outputs, ["hello-start-middle-done"]);
}

#[tokio::test]
async fn test_workflow_one_checkpoint_per_superstep_lineage_and_replay() {
    let storage = Storage::default();
    let (events, _) = read(line(&storage).run("hello".to_owned()).stream()).await;
    let outputs = named(&events, "output");
    let wanted = "hello-start-middle-done";
    assert_eq!(outputs[0].output::<String>().unwrap(), wanted);
    let rounds = named(&events, "superstep_completed").len();
    assert_eq!(rounds, 3);

    let all = new_ones(&storage, "line", &[]).await;
    let counts: Vec<usize> = all.iter().map(|one| one.iteration_count).collect();
    assert_eq!(counts, [0, 1, 2, 3]);
    is_chain(None, &all);
    // A run from each checkpoint but the last one gives the same output.
    for one in &all[..3] {
        let run = line(&storage).resume().checkpoint(&one.checkpoint_id);
        assert_eq!(run.await.unwrap().outputs::<String>(), [wanted]);
    }
}

#[tokio::test]
async fn test_workflow_response_entry_checkpoint_records_response_and_replays() {
    let storage = Storage::default();
    let build = || {
        let hil = Executor::builder("hil").on(|text: String, ctx: Context| async move {
            ctx.ask_with_id::<_, String>("req1", text);
            Ok(())
        });
        let hil = hil.on_answer(
            |question: String, answer: String, ctx: Context<(), String>| async move {
                ctx.output(format!("{question}->{answer}"));
                Ok(())
            },
        );
        let build = WorkflowBuilder::new(hil.build().unwrap()).name("hil");
        build.checkpoints(shared(&storage)).build().unwrap()
    };
    let workflow = build();
    let result = workflow.run("approve".to_owned()).await.unwrap();
    let state = result.final_state();
    assert_eq!(state, Some(RunState::IdleWithPendingRequests));
    let id = &result.requests()[0].request_id;
    let before = new_ones(&storage, "hil", &[]).await;
    let pending = before.last().unwrap();
    assert_eq!(pending.pending_request_info_events.len(), 1);

    let run = workflow.resume().answer(id, "yes".to_owned());
    assert_eq!(run.await.unwrap().outputs::<String>(), ["approve->yes"]);
    let after = new_ones(&storage, "hil", &before).await;
    // The first new checkpoint holds the answer on its way to the executor.
    let entry = &after[0];
    assert_eq!(entry.iteration_count, pending.iteration_count);
    is_chain(Some(&pending.checkpoint_id), &after);
    assert_eq!(entry.pending_request_info_events.len(), 0);
    assert_eq!(entry.messages.len(), 1);

    let run = build().resume().checkpoint(&entry.checkpoint_id);
    assert_eq!(run.await.unwrap().outputs::<String>(), ["approve->yes"]);
}

#[tokio::test]
async fn test_workflow_resume_restores_partially_filled_fan_in_buffer() {
    let storage = Storage::default();
    let build = || {
        let add = |id: &str, word: &'static str| {
            let handler = move |text: String, ctx: Context<String>| async move {
                ctx.send(text + word);
                Ok(())
            };
            Executor::function(id, handler).unwrap()
        };
        let (start, relay) = (add("dispatcher", ""), add("relay", ""));
        let (fast, slow) = (add("fast", "-fast"), add("slow", "-slow"));
        let handler = |mut texts: Vec<String>, ctx: Context<(), String>| async move {
            texts.sort();
            ctx.output(texts.join(", "));
            Ok(())
        };
        let joiner = Executor::function("joiner", handler).unwrap();
        WorkflowBuilder::new(&start)
            .name("fan-in")
            .checkpoints(shared(&storage))
            .edge(&start, &fast)
            .edge(&start, &relay)
            .edge(&relay, &slow)
            .fan_in([&fast, &slow], joiner)
            .build()
            .unwrap()
    };
    let result = build().run("seed".to_owned()).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["seed-fast, seed-slow"]);
    let all = new_ones(&storage, "fan-in", &[]).await;
    let mut half = all
        .iter()
        .filter(|one| one.state.contains_key("_edge_state"));
    let from = &half.next().unwrap().checkpoint_id;
    assert!(half.next().is_none());
    let result = build().resume().checkpoint(from).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["seed-fast, seed-slow"]);
}

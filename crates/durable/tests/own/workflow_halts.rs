//! An executor ends a durable run, also next to others and from an inner workflow.

use agent_framework_durable::durabletask::wire::history_event::EventType;
use agent_framework_durable::durabletask::wire::{
    ExecutionResumedEvent, ExecutionSuspendedEvent, ExecutionTerminatedEvent,
};
use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow, WorkflowBuilder};
use serde_json::json;

use crate::bench::{Bench, End, Notes, Todo, asker, noted, pass, relay, single, sink};

fn halts(id: &str) -> Executor {
    let run = |text: String, ctx: Context<String, String>| {
        ctx.send(text);
        ctx.halt();
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

/// `start` sends to an executor that halts and to another one.
fn beside(other: &Executor) -> Workflow {
    let (start, halts) = (pass("start"), halts("halts"));
    let build = WorkflowBuilder::new(&start).name("beside");
    let build = build.output_from([other]);
    build.fan_out(&start, [&halts, other]).build().unwrap()
}

#[tokio::test]
async fn the_other_steps_of_the_round_still_count() {
    for backwards in [false, true] {
        let mut bench = Bench::new(|| beside(&sink("other")));
        let turn = bench.start("beside", "root", json!("go")).await;
        let turn = if backwards {
            bench.go_on_backwards("root", turn).await
        } else {
            bench.go_on("root", turn).await
        };
        assert_eq!(turn.texts(), ["go"]);
        bench.same_after_restart("root", &turn).await;
    }
}

#[tokio::test]
async fn a_halt_ends_a_run_that_has_an_open_question() {
    let mut bench = Bench::new(|| beside(&asker("other", "approval")));
    let turn = bench.run("beside", "root", json!("go")).await;
    assert_eq!(turn.end, Some(End::Completed(json!([]))));
    assert_eq!(turn.requests(), [""; 0]);
    assert_eq!(turn.status["state"], "completed");
    bench.same_after_restart("root", &turn).await;
}

#[tokio::test]
async fn an_answer_can_end_the_run() {
    let mut bench = Bench::new(|| {
        let asks = |text: String, ctx: Context<String>| {
            ctx.ask_with_id::<String, String>("stop", text);
            async { Ok(()) }
        };
        let takes = |_: String, answer: String, ctx: Context<String>| {
            ctx.send(answer);
            ctx.halt();
            async { Ok(()) }
        };
        let gate = Executor::builder("gate").on(asks).on_answer(takes);
        let (gate, last) = (gate.build().unwrap(), sink("last"));
        let build = WorkflowBuilder::new(&gate).name("answer");
        build.edge(&gate, &last).build().unwrap()
    });
    bench.run("answer", "root", json!("go")).await;
    let turn = bench.answer("root", "stop", json!("yes")).await;
    let turn = bench.go_on("root", turn).await;
    assert_eq!(turn.texts(), [""; 0]);
    bench.same_after_restart("root", &turn).await;
}

/// Two inner workflows start in the same round. The first one ends its run and the outer one.
fn two(notes: &Notes) -> Workflow {
    let inside = |id: &str, name: &str, leaf: &Executor| {
        let inner = single(name, leaf);
        SubWorkflow::new(id, &inner).build().unwrap()
    };
    let start = pass("start");
    let first = inside("first", "inner_halts", &halts("leaf"));
    let second = inside("second", "inner_goes_on", &relay("leaf"));
    let last = noted("last", notes);
    let build = WorkflowBuilder::new(&start).name("two");
    let build = build.fan_out(&start, [&first, &second]);
    build.edge(&second, &last).build().unwrap()
}

#[tokio::test]
async fn an_inner_halt_does_not_wait_for_another_inner_run() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || two(&kept));
    let turn = bench.start("two", "root", json!("go")).await;
    let turn = bench.step("root", turn.only()).await;
    let (first, second) = (turn.todo[0].clone(), turn.todo[1].clone());
    let done = bench.perform("root", &first).await;
    let end = bench.feed("root", vec![done]).await;
    assert_eq!(end.texts(), [""; 0]);
    let halted = ("halted".to_owned(), "first".to_owned());
    assert!(end.events().contains(&halted), "{:?}", end.events());
    assert_eq!(end.status.get("subworkflows"), None);
    // The other inner run goes on alone. Its result comes too late, and nobody takes it.
    let Todo::Child {
        name,
        instance,
        input,
        ..
    } = &second
    else {
        panic!("an inner run: {second:?}");
    };
    let inner = bench.start_as(name, instance, Some("root"), input).await;
    let inner = bench.go_on(instance, inner).await;
    assert!(matches!(inner.end, Some(End::Completed(_))));
    assert_eq!(notes.all(), [""; 0]);
    bench.same_after_restart("root", &end).await;
}

/// Somebody can end a run that somebody paused before. Nothing else would end it.
#[tokio::test]
async fn a_paused_run_can_be_ended() {
    let pause = || EventType::ExecutionSuspended(ExecutionSuspendedEvent::default());
    let stop = || {
        EventType::ExecutionTerminated(ExecutionTerminatedEvent {
            input: Some("\"no more\"".to_owned()),
            ..ExecutionTerminatedEvent::default()
        })
    };
    for is_together in [true, false] {
        let mut bench = Bench::new(|| single("paused", &asker("gate", "approval")));
        bench.run("paused", "root", json!("go")).await;
        let turn = if is_together {
            bench.feed("root", vec![pause(), stop()]).await
        } else {
            let paused = bench.feed("root", vec![pause()]).await;
            assert_eq!(paused.end, None);
            bench.feed("root", vec![stop()]).await
        };
        assert_eq!(turn.end, Some(End::Terminated), "{is_together}");
        assert_eq!(turn.todo, [] as [Todo; 0]);
        bench.same_after_restart("root", &turn).await;
    }
    // A pause alone holds the run, and the end of the pause lets it go on.
    let mut bench = Bench::new(|| single("paused", &pass("start")));
    let turn = bench.start("paused", "root", json!("go")).await;
    let done = bench.perform("root", turn.only()).await;
    let paused = bench.feed("root", vec![pause(), done]).await;
    assert_eq!((paused.end, paused.todo.len()), (None, 0));
    let resume = EventType::ExecutionResumed(ExecutionResumedEvent::default());
    let turn = bench.feed("root", vec![resume]).await;
    assert!(matches!(turn.end, Some(End::Completed(_))), "{turn:?}");
}

//! An executor ends the run.

use std::sync::Arc;

use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, InMemoryCheckpointStorage, RunState, SubWorkflow,
    Workflow, WorkflowBuilder, WorkflowEvent,
};
use futures_util::StreamExt as _;

/// Gives its input as an output, sends it on, and ends the run for the text `stop`.
fn guard(id: &str) -> Executor {
    let handler = |text: String, ctx: Context<String, String>| async move {
        if text == "stop" {
            ctx.halt();
        }
        ctx.output(format!("{} saw {text}", ctx.executor_id()));
        ctx.send(text);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

/// `guard`, and `after` behind it.
fn pair() -> Workflow {
    let (first, after) = (guard("guard"), guard("after"));
    WorkflowBuilder::new(&first)
        .name("pair")
        .edge(&first, &after)
        .build()
        .unwrap()
}

#[tokio::test]
async fn a_halt_ends_the_run_after_its_round() {
    let workflow = pair();
    let result = in_time(workflow.run("stop".to_owned()).into_future()).await;
    let result = result.unwrap();
    assert_eq!(result.outputs::<String>(), ["guard saw stop"]);
    assert!(result.is_halted());
    assert_eq!(result.final_state(), Some(RunState::Idle));
    let halts = result.events().iter().filter(
        |event| matches!(event, WorkflowEvent::Halted { executor_id } if &**executor_id == "guard"),
    );
    assert_eq!(halts.count(), 1);

    // Nothing of the ended run is left for the next one.
    let result = in_time(workflow.run("go".to_owned()).into_future()).await;
    let result = result.unwrap();
    assert_eq!(result.outputs::<String>(), ["guard saw go", "after saw go"]);
    assert!(!result.is_halted());
}

/// The limit of rounds is no error when the last round ends the run.
#[tokio::test]
async fn a_halt_in_the_last_round_is_no_error() {
    let (first, after) = (guard("guard"), guard("after"));
    let build = WorkflowBuilder::new(&first).edge(&first, &after);
    let workflow = build.max_iterations(1).build().unwrap();
    let run = workflow.run("stop".to_owned()).into_future();
    assert!(in_time(run).await.unwrap().is_halted());
}

/// The other executors of the round finish, and their questions are closed.
#[tokio::test]
async fn a_halt_closes_the_open_questions() {
    let start = Executor::function("start", |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    });
    let start = start.unwrap();
    let asks = Executor::builder("asks")
        .on(|text: String, ctx: Context| async move {
            ctx.ask_with_id::<_, String>("asked", text);
            Ok(())
        })
        .on_answer(|_: String, _: String, _: Context| async { Ok(()) });
    let asks = asks.build().unwrap();
    let ends = guard("ends");
    let build = WorkflowBuilder::new(&start).fan_out(&start, [&asks, &ends]);
    let workflow = build.build().unwrap();
    let result = in_time(workflow.run("stop".to_owned()).into_future()).await;
    let result = result.unwrap();
    assert_eq!(result.requests().len(), 0);
    assert_eq!(workflow.open_requests().len(), 0);
    assert_eq!(workflow.status(), RunState::Idle);
    let late = workflow.resume().answer("asked", "yes".to_owned());
    in_time(late.into_future()).await.unwrap_err();
}

/// A fan-in that got one of two messages starts empty in the next run.
#[tokio::test]
async fn a_halt_empties_a_half_full_join() {
    let start = Executor::function("start", |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    });
    let start = start.unwrap();
    let (left, right) = (guard("left"), {
        let slow = |text: String, ctx: Context<String, String>| async move {
            if text != "stop" {
                ctx.send(text);
            }
            Ok(())
        };
        Executor::function("right", slow).unwrap()
    });
    let join = Executor::function(
        "join",
        |texts: Vec<String>, ctx: Context<(), String>| async move {
            ctx.output(texts.join("+"));
            Ok(())
        },
    );
    let join = join.unwrap();
    let build = WorkflowBuilder::new(&start)
        .fan_out(&start, [&left, &right])
        .fan_in([&left, &right], &join);
    let workflow = build.output_from([&join]).build().unwrap();
    let ended = in_time(workflow.run("stop".to_owned()).into_future()).await;
    assert!(ended.unwrap().is_halted());
    let result = in_time(workflow.run("go".to_owned()).into_future()).await;
    assert_eq!(result.unwrap().outputs::<String>(), ["go+go"]);
}

/// The checkpoint of an ended run has nothing that could go on.
#[tokio::test]
async fn an_ended_run_does_not_go_on_from_its_checkpoint() {
    let workflow = pair();
    let storage = InMemoryCheckpointStorage::new();
    let run = workflow.run("stop".to_owned());
    let run = run.storage(Arc::new(storage.clone()));
    in_time(run.into_future()).await.unwrap();
    let last = storage.latest("pair").await.unwrap().unwrap();
    assert_eq!(last.messages.len(), 0);
}

/// An inner workflow ends the outer run. What it gave until then is an output, or it goes away with the messages.
#[tokio::test]
async fn an_inner_halt_ends_the_outer_run() {
    let step = SubWorkflow::new("step", &pair()).direct_output();
    let outer = WorkflowBuilder::new(step.build().unwrap()).build().unwrap();
    let result = in_time(outer.run("stop".to_owned()).into_future()).await;
    let result = result.unwrap();
    assert!(result.is_halted());
    assert_eq!(result.outputs::<String>(), ["guard saw stop"]);

    let (step, last) = (SubWorkflow::new("step", &pair()), guard("last"));
    let step = step.build().unwrap();
    let outer = WorkflowBuilder::new(&step).edge(&step, &last);
    let outer = outer.build().unwrap();
    let result = in_time(outer.run("stop".to_owned()).into_future()).await;
    let result = result.unwrap();
    assert!(result.is_halted());
    assert_eq!(result.outputs::<String>(), [""; 0]);
}

/// Somebody drops a run after its halt. The next run does all its rounds.
#[tokio::test]
async fn a_dropped_halt_does_not_end_the_next_run() {
    let quiet = |text: String, ctx: Context<String>| async move {
        if text == "stop" {
            ctx.halt();
        } else {
            ctx.send(text);
        }
        Ok(())
    };
    let (quiet, after) = (Executor::function("quiet", quiet).unwrap(), guard("after"));
    let build = WorkflowBuilder::new(&quiet).edge(&quiet, &after);
    let workflow = build.build().unwrap();
    let mut stream = workflow.run("stop".to_owned()).stream();
    let halted = in_time(async {
        while let Some(event) = stream.next().await {
            if matches!(event.unwrap(), WorkflowEvent::Halted { .. }) {
                return true;
            }
        }
        false
    });
    assert!(halted.await);
    drop(stream);
    let result = in_time(workflow.run("go".to_owned()).into_future()).await;
    let outputs = result.unwrap().outputs::<String>();
    assert_eq!(outputs, ["after saw go"]);
}

/// The first executor sets the value, and the next one reads it.
#[tokio::test]
async fn a_first_value_is_set_once() {
    let counter = |id: &str, first: i64| {
        let handler = move |go: bool, ctx: Context<bool, i64>| async move {
            ctx.output(ctx.get_or_set_state("count", || first)?);
            ctx.send(go);
            Ok(())
        };
        Executor::function(id, handler).unwrap()
    };
    let (one, two) = (counter("one", 7), counter("two", 9));
    let workflow = WorkflowBuilder::new(&one).edge(&one, &two).build();
    let result = in_time(workflow.unwrap().run(true).into_future()).await;
    assert_eq!(result.unwrap().outputs::<i64>(), [7, 7]);
}

//! .NET: `SampleSmokeTest.cs`.

use std::sync::Arc;

use agent_framework_workflows::{
    CheckpointStorage, Context, Executor, FileCheckpointStorage, SubWorkflow, Workflow,
    WorkflowBuilder,
};

use super::helpers::{done, failed, storage};

/// One executor asks for a number, the other one compares it with 42 and sends a hint back until the number is right.
fn game() -> Workflow {
    let build = Executor::builder("guess").on(|hint: String, ctx: Context| async move {
        ctx.ask::<_, i64>(hint);
        Ok(())
    });
    let build = build.on_answer(|_: String, guess: i64, ctx: Context<i64>| async move {
        ctx.send(guess);
        Ok(())
    });
    let judge = |guess: i64, ctx: Context<String, String>| async move {
        match guess.cmp(&42) {
            std::cmp::Ordering::Less => ctx.send("too low".to_owned()),
            std::cmp::Ordering::Greater => ctx.send("too high".to_owned()),
            std::cmp::Ordering::Equal => ctx.output("You guessed correctly! You Win!".to_owned()),
        }
        Ok(())
    };
    let guess = build.build().unwrap();
    let judge = Executor::function("judge", judge).unwrap();
    let build = WorkflowBuilder::new(&guess)
        .name("game")
        .edge(&guess, &judge)
        .edge(&judge, &guess);
    build.build().unwrap()
}

/// Gives these numbers, one for each question, and gives back the hints and what the game shows at the end.
async fn play(workflow: &Workflow, guesses: &[i64]) -> (Vec<String>, Vec<String>) {
    let (mut hints, mut shown) = (Vec::new(), Vec::new());
    for guess in guesses {
        let open = workflow.open_requests();
        assert_eq!(open.len(), 1);
        hints.push(open[0].data.get::<String>().unwrap());
        let answer = workflow
            .resume()
            .answer(open[0].request_id.as_str(), *guess);
        shown = done(answer).await.outputs::<String>();
    }
    assert_eq!(workflow.open_requests().len(), 0);
    (hints, shown)
}

const WIN: &str = "You guessed correctly! You Win!";

#[tokio::test]
async fn test_run_sample_step4_async() {
    let workflow = game();
    done(workflow.run("start".to_owned())).await;
    let (hints, shown) = play(&workflow, &[25, 60, 42]).await;
    assert_eq!(hints, ["start", "too low", "too high"]);
    assert_eq!(shown, [WIN]);
}

/// Plays to the end, goes back to the question after the first guess, and plays to the end again.
async fn play_two_times(storage: Arc<dyn CheckpointStorage>, in_new_workflow: bool) {
    let workflow = game();
    let run = workflow.run("start".to_owned());
    done(run.storage(Arc::clone(&storage))).await;
    let request = workflow.open_requests()[0].request_id.clone();
    let first = workflow.resume().answer(request, 25_i64);
    done(first.storage(Arc::clone(&storage))).await;
    let id = workflow.last_checkpoint_id().unwrap();
    let (hints, shown) = play(&workflow, &[60, 42]).await;
    assert_eq!(
        (hints, shown),
        (
            vec!["too low".to_owned(), "too high".to_owned()],
            vec![WIN.to_owned()]
        )
    );

    let workflow = if in_new_workflow { game() } else { workflow };
    done(workflow.resume().checkpoint(id).storage(storage)).await;
    let (hints, shown) = play(&workflow, &[30, 42]).await;
    assert_eq!(hints, ["too low", "too low"]);
    assert_eq!(shown, [WIN]);
}

#[tokio::test]
async fn test_run_sample_step5_async() {
    play_two_times(storage(), false).await;
}

#[tokio::test]
async fn test_run_sample_step5a_async() {
    play_two_times(storage(), true).await;
}

#[tokio::test]
async fn test_run_sample_step5b_async() {
    let folder = std::env::temp_dir().join(format!("game-{}", uuid::Uuid::new_v4()));
    let files = FileCheckpointStorage::new(&folder).unwrap();
    play_two_times(Arc::new(files), true).await;
    std::fs::remove_dir_all(folder).unwrap();
}

/// Writes the text into the state and sends its key.
fn read() -> Executor {
    let handler = |text: String, ctx: Context<String>| async move {
        ctx.set_state("text", text)?;
        ctx.send("text".to_owned());
        Ok(())
    };
    Executor::function("read", handler).unwrap()
}

/// Removes the spaces of the text in the state.
fn trim() -> Executor {
    let handler = |key: String, ctx: Context<String, String>| async move {
        let text: Option<String> = ctx.get_state(&key)?;
        let text = text.ok_or("the state has no text")?;
        ctx.set_state(key.clone(), text.trim())?;
        ctx.send(key.clone());
        ctx.output(key);
        Ok(())
    };
    Executor::function("trim", handler).unwrap()
}

/// Shows the length of the text in the state.
fn count() -> Executor {
    let handler = |key: String, ctx: Context<(), i64>| async move {
        let text: Option<String> = ctx.get_state(&key)?;
        let count = text.ok_or("the state has no text")?.chars().count();
        ctx.output(i64::try_from(count)?);
        Ok(())
    };
    Executor::function("count", handler).unwrap()
}

#[tokio::test]
async fn test_run_sample_step14_shared_state_works_within_subworkflow_async() {
    let (read, trim, count) = (read(), trim(), count());
    let build = WorkflowBuilder::new(&read).chain([&read, &trim, &count]);
    let inner = build.output_from([&count]).build().unwrap();
    let nested = SubWorkflow::new("nested", &inner).direct_output();
    let workflow = WorkflowBuilder::new(nested.build().unwrap())
        .build()
        .unwrap();
    let result = done(workflow.run("    Lorem ipsum    ".to_owned())).await;
    assert_eq!(result.outputs::<i64>(), [11]);
}

#[tokio::test]
async fn test_run_sample_step14a_shared_state_isolated_across_subworkflow_boundary_async() {
    let (read, count) = (read(), count());
    let inner = WorkflowBuilder::new(trim()).build().unwrap();
    let nested = SubWorkflow::new("nested", &inner).build().unwrap();
    let build = WorkflowBuilder::new(&read).chain([&read, &nested, &count]);
    let workflow = build.build().unwrap();
    let error = failed(workflow.run("    Lorem ipsum    ".to_owned())).await;
    assert!(error.message().contains("the state has no text"), "{error}");
}

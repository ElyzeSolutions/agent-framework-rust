//! The limit in bytes, with a small number in place of 1 GiB.

use agent_framework_workflows::{Context, Executor, WorkflowBuilder};

use super::*;

/// A workflow that keeps its last text, and says how long the one before was.
fn remembering(most: usize) -> WorkflowState {
    let make = || -> Result<Workflow> {
        let keep = |text: String, context: Context<(), usize>| async move {
            let before: Option<String> = context.get_state("text")?;
            context.set_state("text", &text)?;
            context.output(before.map_or(0, |before| before.len()));
            Ok(())
        };
        let keep = Executor::function("keep", keep)?;
        WorkflowBuilder::new(&keep).name("flow").build()
    };
    WorkflowState::within(
        most,
        "flow".into(),
        Box::new(move || Box::pin(std::future::ready(make()))),
    )
}

/// Sends a text of this length, and gives the length of the one before.
async fn say(state: &WorkflowState, chat: &str, length: usize) -> usize {
    let key = state.key(&Owner::new("ana").unwrap(), chat).unwrap();
    let turn = state.open(&key, &StopToken::new()).await.unwrap();
    let result = turn.run(|workflow| workflow.run("x".repeat(length))).await;
    result.unwrap().outputs::<usize>()[0]
}

#[tokio::test]
async fn the_checkpoints_of_all_conversations_have_a_limit_in_bytes() {
    let state = remembering(100_000);
    for chat in ["1", "2", "3"] {
        assert_eq!(say(&state, chat, 20_000).await, 0);
    }
    // The oldest conversation goes.
    assert_eq!(say(&state, "3", 20_000).await, 20_000);
    assert_eq!(say(&state, "1", 1).await, 0);

    // One that is too large alone gets its answer, pushes nobody out and is not kept.
    assert_eq!(say(&state, "large", 200_000).await, 0);
    assert_eq!(say(&state, "3", 1).await, 20_000);
    assert_eq!(say(&state, "large", 1).await, 0);
}

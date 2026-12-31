use agent_framework_core::types::Message;
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder, WorkflowEvent};

use crate::helpers::{named, read};

/// `choose` gets the builder, the first and the last executor.
fn workflow(
    choose: impl FnOnce(WorkflowBuilder, &Executor, &Executor) -> WorkflowBuilder,
) -> Workflow {
    let start = Executor::function(
        "_start",
        |_: Vec<Message>, ctx: Context<String, String>| async move {
            ctx.output("from-start".to_owned());
            ctx.send("downstream".to_owned());
            Ok(())
        },
    )
    .unwrap();
    let last = Executor::function(
        "_downstream",
        |_: String, ctx: Context<(), String>| async move {
            ctx.output("from-downstream".to_owned());
            Ok(())
        },
    )
    .unwrap();
    let build = WorkflowBuilder::new(&start).edge(&start, &last);
    choose(build, &start, &last).build().unwrap()
}

fn input() -> Vec<Message> {
    vec![Message::user("hi")]
}

fn texts(events: &[WorkflowEvent], name: &str) -> Vec<String> {
    let events = named(events, name).into_iter();
    events
        .map(|one| one.data().unwrap().get().unwrap())
        .collect()
}

const NONE: [&str; 0] = [];

#[tokio::test]
async fn test_strict_mode_designated_executor_emits_output_events() {
    let workflow = workflow(|build, start, _| build.output_from([start]));
    let (events, _) = read(workflow.run(input()).stream()).await;
    assert_eq!(texts(&events, "output"), ["from-start"]);
    assert_eq!(texts(&events, "intermediate"), NONE);
}

#[tokio::test]
async fn test_intermediate_designated_executor_emits_intermediate_events() {
    let workflow = workflow(|build, _, last| build.intermediate_from([last]));
    let (events, _) = read(workflow.run(input()).stream()).await;
    assert_eq!(texts(&events, "output"), NONE);
    assert_eq!(texts(&events, "intermediate"), ["from-downstream"]);
}

#[tokio::test]
async fn test_omitted_selection_keeps_all_yields_as_output() {
    let workflow = workflow(|build, _, _| build);
    let (events, _) = read(workflow.run(input()).stream()).await;
    assert_eq!(texts(&events, "output"), ["from-start", "from-downstream"]);
    assert_eq!(texts(&events, "intermediate"), NONE);
}

#[tokio::test]
async fn test_strict_mode_get_outputs_returns_only_designated() {
    let workflow =
        workflow(|build, start, last| build.output_from([last]).intermediate_from([start]));
    let result = workflow.run(input()).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["from-downstream"]);
    assert_eq!(result.intermediate_outputs::<String>(), ["from-start"]);
}

#[tokio::test]
async fn test_hidden_yields_remain_in_executor_completion_events() {
    let workflow = workflow(|build, _, last| build.output_from([last]));
    let result = workflow.run(input()).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["from-downstream"]);
    assert_eq!(result.intermediate_outputs::<String>(), NONE);
    let completed = named(result.events(), "executor_completed");
    let WorkflowEvent::ExecutorCompleted { executor_id, data } = completed[0] else {
        panic!("{completed:?}");
    };
    assert_eq!(&**executor_id, "_start");
    let data: Vec<String> = data.iter().map(|one| one.get().unwrap()).collect();
    assert_eq!(data, ["downstream", "from-start"]);
}

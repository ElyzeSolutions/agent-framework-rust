use agent_framework_workflows::{Context, Executor, SubWorkflow, WorkflowBuilder, WorkflowEvent};

use crate::helpers::{named, output_executor, read};

#[tokio::test]
async fn test_sub_workflow_intermediate_outputs_propagate_to_parent() {
    let emit = |text: String, ctx: Context<String, String>| async move {
        ctx.output(format!("progress: {text}"));
        ctx.send(text);
        Ok(())
    };
    let progress = Executor::function("progress_emitter", emit).unwrap();
    let finish = |text: String, ctx: Context<(), String>| async move {
        ctx.output(format!("final: {text}"));
        Ok(())
    };
    let finish = Executor::function("finalizer", finish).unwrap();
    let child = WorkflowBuilder::new(&progress)
        .edge(&progress, &finish)
        .output_from([&finish])
        .intermediate_from([&progress])
        .build()
        .unwrap();
    let sub = SubWorkflow::new("sub", &child).build().unwrap();
    let sink = output_executor("parent_sink");
    let build = WorkflowBuilder::new(&sub)
        .edge(&sub, &sink)
        .output_from([&sink]);
    let parent = build.build().unwrap();

    let (events, error) = read(parent.run("hello".to_owned()).stream()).await;
    assert!(error.is_none());
    let progress = named(&events, "intermediate");
    assert_eq!(progress.len(), 1);
    assert_eq!(progress[0].executor_id(), Some("sub"));
    let data = progress[0].data().unwrap().get::<String>();
    assert_eq!(data.as_deref(), Some("progress: hello"));
    let last = events
        .iter()
        .find(|one| one.executor_id() == Some("parent_sink") && one.name() == "output");
    let last = last.and_then(WorkflowEvent::output::<String>);
    assert_eq!(last.as_deref(), Some("final: hello"));
}

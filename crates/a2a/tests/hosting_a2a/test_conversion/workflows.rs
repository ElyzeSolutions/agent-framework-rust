//! The end of a real workflow.

use agent_framework_a2a::a2a_from_workflow;
use agent_framework_testkit::in_time;
use agent_framework_workflows::{Context, Executor, WorkflowBuilder};

use super::*;

#[tokio::test]
async fn test_a2a_from_workflow_run_rejects_pending_input() {
    let review = Executor::builder("review")
        .on(|text: String, ctx: Context<(), String>| async move {
            ctx.output(text);
            ctx.ask::<_, bool>(json!({"question": "Approve?"}));
            Ok(())
        })
        .on_answer(|_: Value, _: bool, _: Context<(), String>| async move { Ok(()) });
    let review = review.build().unwrap();
    let workflow = WorkflowBuilder::new(&review).build().unwrap();
    let result = in_time(workflow.run("Release".to_owned()).into_future());
    let error = a2a_from_workflow(&result.await.unwrap(), None).unwrap_err();
    assert!(
        error.message().contains("requires external input"),
        "{error}"
    );
}

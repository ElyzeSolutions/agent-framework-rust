//! Workflows as functions.

use std::sync::Arc;

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{
    CheckpointStorage as _, FunctionWorkflow, InMemoryCheckpointStorage, RunContext, Step,
};
use serde_json::json;

/// Plain JSON that does not fit is found when the step reads it, and the step then fails.
#[tokio::test]
async fn an_unreadable_answer_fails_the_step() {
    let workflow = FunctionWorkflow::builder("wf", |number: i64, run: RunContext| async move {
        let review = Step::new("review", |number: i64, run: RunContext| async move {
            run.ask_with_id::<_, String>("r1", number).await
        });
        run.step(&review, number).await
    });
    let workflow = workflow.build();
    workflow.run(1_i64).await.unwrap();
    let error = workflow.resume().answer("r1", json!(5)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    assert!(
        error.to_string().contains("Response type mismatch"),
        "{error}"
    );
}

/// The name is the identity of a step, so two different steps cannot share one.
#[tokio::test]
async fn two_steps_with_one_name_are_refused() {
    let storage = InMemoryCheckpointStorage::new();
    let workflow = FunctionWorkflow::builder("wf", |number: i64, run: RunContext| async move {
        let one = Step::new("same", |number: i64, _| async move { Ok(number + 1) });
        let other = Step::new("same", |number: i64, _| async move { Ok(number + 2) });
        run.step(&one, number).await?;
        run.step(&other, number).await
    });
    let workflow = workflow.checkpoints(Arc::new(storage.clone())).build();
    let error = workflow.run(1_i64).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    assert!(error.to_string().contains("Two different steps"), "{error}");
    assert_eq!(storage.list("wf").await.unwrap().len(), 1);
}

/// Two questions at the same time are two requests. One answer is not enough, and it is not lost.
#[tokio::test]
async fn two_questions_at_once() {
    let workflow = FunctionWorkflow::builder("wf", |_: i64, run: RunContext| async move {
        let one = run.ask_with_id::<_, i64>("a", 1_i64);
        let other = run.ask_with_id::<_, i64>("b", 2_i64);
        tokio::try_join!(one, other).map(|(one, other)| vec![one, other])
    });
    let workflow = workflow.build();
    let paused = workflow.run(1_i64).await.unwrap();
    assert_eq!(paused.requests().len(), 2);
    let paused = workflow.resume().answer("b", 20_i64).await.unwrap();
    assert_eq!(paused.requests()[0].request_id, "a");
    let result = workflow.resume().answer("a", 10_i64).await.unwrap();
    assert_eq!(result.outputs::<Vec<i64>>(), [[10, 20]]);
}

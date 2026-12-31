//! .NET: `ExecutorRouteGeneratorTests.cs`. There a generator reads attributes; here the signature of a handler says the same.

use agent_framework_workflows::{
    Context, DataType, DataTypes, Executor, HandlerResult, WorkflowBuilder, WorkflowData,
};

use super::helpers::done;

/// An executor for each type of message.
fn echo<T: WorkflowData, S: DataTypes>(id: &str) -> Executor {
    let handle = |message: T, ctx: Context<S, T>| async move {
        ctx.output(message);
        Ok(())
    };
    Executor::builder(id).on(handle).build().unwrap()
}

#[tokio::test]
async fn single_handler_with_array_result_generates_typed_route() {
    async fn count(texts: Vec<String>, ctx: Context<(), Vec<u64>>) -> HandlerResult {
        ctx.output(vec![texts.len() as u64]);
        Ok(())
    }
    let executor = Executor::builder("test").on(count).build().unwrap();
    assert_eq!(executor.input_types(), [<Vec<String>>::data_type()]);
    let outputs = executor.workflow_output_types();
    assert_eq!(outputs, [<Vec<u64>>::data_type()]);
    let workflow = WorkflowBuilder::new(executor).build().unwrap();
    let end = done(workflow.run(vec!["a".to_owned(), "b".to_owned()])).await;
    assert_eq!(end.outputs::<Vec<u64>>(), [vec![2]]);
}

#[test]
fn class_with_no_message_handlers_does_not_generate() {
    let error = Executor::builder("test").build().unwrap_err();
    assert_eq!(
        error.to_string(),
        "Executor 'test' has no handlers defined."
    );
}

#[tokio::test]
async fn generic_executor_generates_correctly() {
    let texts = echo::<String, ()>("generic");
    assert_eq!(texts.input_types(), [String::data_type()]);
    let numbers = echo::<i64, ()>("generic");
    assert_eq!(numbers.input_types(), [i64::data_type()]);
    let workflow = WorkflowBuilder::new(numbers).build().unwrap();
    assert_eq!(done(workflow.run(3_i64)).await.outputs::<i64>(), [3]);
}

#[test]
fn protocol_only_generic_executor_generates_correctly() {
    let executor = echo::<String, bool>("generic");
    let sent: Vec<DataType> = vec![bool::data_type()];
    assert_eq!(executor.output_types(), sent);
    assert_eq!(executor.workflow_output_types(), [String::data_type()]);
}

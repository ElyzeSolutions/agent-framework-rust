//! `OutputConverterWorkflowTests.cs`: what the caller sees of workflows with functions and with other workflows.
//!
//! .NET also gives an item for each step of a workflow. Python and Rust give only what the workflow says.

use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow, WorkflowBuilder};
use serde_json::json;

use crate::support::Reply;
use crate::support::flows::{Flows, flow, texts};

/// The items and the parts of a text in the stream of an answer.
fn counts(reply: &Reply) -> [usize; 2] {
    let count = |kind| reply.events_of(kind).len();
    ["response.output_item.added", "response.output_text.delta"].map(count)
}

async fn assert_says(make: impl Fn() -> Workflow + Send + Sync + 'static, text: &str) {
    let caller = Flows::new(make).caller();
    let reply = caller.send("hello", json!({"stream": true})).await;
    assert_eq!(texts(&reply.complete()), [text]);
    assert_eq!(counts(&reply), [1, 1]);
}

#[tokio::test]
async fn code_executor_pattern_produces_correct_events_async() {
    let make = || {
        let upper = |text: String, ctx: Context<String>| async move {
            ctx.send(text.to_uppercase());
            Ok(())
        };
        let format = |text: String, ctx: Context<(), String>| async move {
            ctx.output(format!("Formatted: {text}"));
            Ok(())
        };
        let upper = Executor::function("uppercase_fn", upper).unwrap();
        let format = Executor::function("format", format).unwrap();
        let build = WorkflowBuilder::new(&upper).edge(&upper, &format);
        build.build().unwrap()
    };
    assert_says(make, "Formatted: HELLO").await;
}

#[tokio::test]
async fn subworkflow_pattern_produces_correct_events_async() {
    let make = || {
        let inner = |_: String, ctx: Context<(), String>| async move {
            ctx.output("Sub-workflow output".to_owned());
            Ok(())
        };
        let inner = flow(&Executor::function("inner", inner).unwrap());
        let host = SubWorkflow::new("sub_workflow_host", &inner).direct_output();
        flow(&host.build().unwrap())
    };
    assert_says(make, "Sub-workflow output").await;
}

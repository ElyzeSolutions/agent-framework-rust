//! Runs of workflows.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_testkit::{FakeClient, say};
use agent_framework_workflows::{
    AgentExecutor, AgentExecutorResponse, Context, Executor, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use super::{one_step, whole, workflow_site};
use crate::helpers::{chat_agent, sequential_workflow};
use crate::site::{of_type, types};

const ADDED: &str = "response.output_item.added";

/// The events of a run, which must end well.
async fn events_of(workflow: Workflow, input: &str) -> Vec<Value> {
    let events = workflow_site(workflow).run("workflow", json!(input)).await;
    assert_eq!(types(&events).last(), Some(&"response.completed"));
    events
}

/// An executor with a real agent.
fn agent_node(client: &FakeClient, id: &str) -> Executor {
    let agent = Arc::new(chat_agent(client, id, id));
    AgentExecutor::new(agent).id(id).build().unwrap()
}

#[tokio::test]
async fn test_workflow_streaming_execution() {
    let workflow = one_step(|input: String| format!("Processed: {input}"));
    let events = events_of(workflow, "hello workflow").await;
    let text = events.last().unwrap()["response"]["output"][0]["content"][0]["text"].clone();
    assert_eq!(text, "Processed: hello workflow");
}

#[tokio::test]
async fn test_workflow_sync_execution() {
    let site = workflow_site(one_step(|text: String| format!("Echo: {text}")));
    let order = json!({
        "metadata": { "entity_id": "workflow" },
        "input": "test input",
        "stream": false,
    });
    let response = whole(&site, order).await;
    assert_eq!(
        response["output"][0]["content"][0]["text"],
        "Echo: test input"
    );
}

#[tokio::test]
async fn test_full_pipeline_workflow_events_are_json_serializable() {
    let node = agent_node(&FakeClient::default(), "agent_node");
    let workflow = WorkflowBuilder::new(&node).build().unwrap();
    let events = events_of(workflow, "Test workflow serialization").await;
    let actions = of_type(&events, "response.output_item.done");
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0]["item"]["executor_id"], "agent_node");
    let output = &events.last().unwrap()["response"]["output"];
    let text = output.to_string();
    assert!(
        text.contains("test response - Test workflow serialization"),
        "{text}"
    );
}

#[tokio::test]
async fn test_full_pipeline_sequential_workflow() {
    let (workflow, client) = sequential_workflow();
    let events = events_of(workflow, "Write about testing best practices").await;
    assert_eq!(client.calls(), 2);
    assert_eq!(of_type(&events, "response.output_item.done").len(), 2);
}

#[tokio::test]
async fn test_full_pipeline_concurrent_workflow() {
    let texts = ["Research findings", "Analysis", "Summary"];
    let client = FakeClient::new(texts.map(say));
    let nodes = ["researcher", "analyst", "summarizer"].map(|id| agent_node(&client, id));
    let send = |text: String, ctx: Context<String>| {
        ctx.send(text);
        async { Ok(()) }
    };
    let start = Executor::function("dispatch", send).unwrap();
    let join = |all: Vec<AgentExecutorResponse>, ctx: Context<(), String>| {
        ctx.output(format!("{} answers", all.len()));
        async { Ok(()) }
    };
    let last = Executor::function("join", join).unwrap();
    let workflow = WorkflowBuilder::new(&start).fan_out(&start, &nodes);
    let workflow = workflow.fan_in(&nodes, &last).build().unwrap();
    let events = events_of(workflow, "Analyze market trends for Q4").await;
    assert_eq!(client.calls(), 3);
    let output = events.last().unwrap()["response"]["output"].to_string();
    assert!(output.contains("3 answers"), "{output}");
}

#[tokio::test]
async fn test_full_pipeline_workflow_output_event_serialization() {
    let start = Executor::function(
        "outputter",
        |text: String, ctx: Context<(), Value>| async move {
            ctx.output(json!(format!("First output: {text}")));
            ctx.output(json!("Second output: processed"));
            ctx.output(json!({ "final": "result", "data": [1, 2, 3] }));
            Ok(())
        },
    );
    let workflow = WorkflowBuilder::new(start.unwrap()).build().unwrap();
    let events = events_of(workflow, "Test output events").await;
    let items = of_type(&events, ADDED).into_iter();
    let texts: Vec<&str> = items
        .filter_map(|event| event["item"]["content"][0]["text"].as_str())
        .collect();
    assert_eq!(texts.len(), 3);
    assert_eq!(texts[0], "First output: Test output events");
    assert_eq!(texts[1], "Second output: processed");
    assert!(texts[2].contains("result"), "{texts:?}");
}

#[tokio::test]
async fn test_workflow_error_yields_dict_event_without_crash() {
    let start = Executor::function("bad", |_: String, _: Context| async {
        let text = "Sorry, something went wrong.";
        Err(Error::new(ErrorKind::InvalidValue, text).into())
    });
    let workflow = WorkflowBuilder::new(start.unwrap()).sensitive_data(true);
    let site = workflow_site(workflow.build().unwrap());
    let events = site.run("workflow", json!("hello")).await;
    let ends = of_type(&events, "response.failed");
    assert_eq!(ends.len(), 1);
    let text = ends[0]["response"]["error"]["message"].as_str().unwrap();
    assert!(text.contains("Sorry, something went wrong."), "{text}");
}

//! A workflow as a tool.

use std::sync::Arc;

use agent_framework_core::StopToken;
use agent_framework_core::types::{AgentResponse, ErrorKind, Message, Result};
use agent_framework_hosting::{AgentState, WorkflowState};
use agent_framework_hosting_mcp::{
    AgentMcpServer, AgentMcpTool, McpOwnerRule, McpTool, WorkflowMcpTool, mcp_from_workflow,
};
use agent_framework_testkit::{ActingAgent, Logs, in_time};
use agent_framework_workflows::{Context, DataValue, Executor, Workflow, WorkflowBuilder};
use serde_json::json;
use tokio::sync::Semaphore;

use crate::common::{ana, arguments, text};
use crate::server::{asking, connect};

fn gate(permits: usize) -> Arc<Semaphore> {
    Arc::new(Semaphore::new(permits))
}

/// Counts its runs in the state of the workflow, and waits for a permit.
fn counting(gate: &Arc<Semaphore>, entered: &Arc<Semaphore>) -> WorkflowState {
    let (gate, entered) = (Arc::clone(gate), Arc::clone(entered));
    let build = move || -> Result<Workflow> {
        let (gate, entered) = (Arc::clone(&gate), Arc::clone(&entered));
        let step = Executor::function("step", move |_: String, ctx: Context<(), u32>| {
            let (gate, entered) = (Arc::clone(&gate), Arc::clone(&entered));
            async move {
                entered.add_permits(1);
                let _permit = gate.acquire().await?;
                let count = ctx.get_state::<u32>("count")?.unwrap_or_default() + 1;
                ctx.set_state("count", count)?;
                ctx.output(count);
                Ok(())
            }
        })?;
        WorkflowBuilder::new(&step).name("count it").build()
    };
    WorkflowState::new("count it", move || std::future::ready(build()))
}

fn tool(gate: &Arc<Semaphore>, entered: &Arc<Semaphore>) -> WorkflowMcpTool {
    let tool = WorkflowMcpTool::builder::<String>(counting(gate, entered));
    tool.argument("task").build().unwrap()
}

#[tokio::test]
async fn calls_at_once_share_nothing() {
    let (closed, entered) = (gate(0), gate(0));
    let tool = tool(&closed, &entered);
    let stop = StopToken::new();
    let call = || tool.call_tool("count_it", arguments(&json!({"task": "a"})), &stop);
    let both = async { tokio::join!(call(), call()) };
    let release = async {
        entered.acquire_many(2).await.unwrap().forget();
        closed.add_permits(1);
    };
    let ((one, two), ()) = in_time(async { tokio::join!(both, release) }).await;
    assert_eq!(text(&one.unwrap()), "1");
    assert_eq!(text(&two.unwrap()), "1");
}

#[tokio::test]
async fn a_stopped_call_ends_its_workflow() {
    let (closed, entered) = (gate(0), gate(0));
    let tool = tool(&closed, &entered);
    let stop = StopToken::new();
    let call = tool.call_tool("count_it", arguments(&json!({"task": "a"})), &stop);
    let halt = async {
        entered.acquire().await.unwrap().forget();
        stop.stop("enough");
    };
    let (end, ()) = in_time(async { tokio::join!(call, halt) }).await;
    assert_eq!(end.unwrap().is_error, Some(true));
    // The test, the function and its first workflow, which never runs, have the gate. The workflow of the call is gone.
    assert_eq!(Arc::strong_count(&closed), 3);
}

#[tokio::test]
async fn a_workflow_with_another_input_is_refused() {
    let state = counting(&gate(0), &gate(0));
    let tool = WorkflowMcpTool::builder::<bool>(state).build().unwrap();
    let logs = Logs::start();
    let error = tool.definition().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(
        logs.texts()
            .join(" ")
            .contains("input type of its MCP tool")
    );

    let arguments = arguments(&json!({"input": true}));
    let end = tool
        .call_tool("count_it", arguments, &StopToken::new())
        .await;
    assert_eq!(text(&end.unwrap()), "Error executing tool count_it");
}

#[tokio::test]
async fn an_agent_and_a_workflow_are_in_one_server() {
    let open = gate(1);
    let agent = AgentMcpTool::builder(AgentState::new(ActingAgent::saying("ok")));
    let agent = agent.name("agent").description("d").build().unwrap();
    let tools = [McpTool::from(agent), McpTool::from(tool(&open, &gate(0)))];
    let owners = McpOwnerRule::new(|_| Some(ana()));
    let client = connect(AgentMcpServer::new(tools, owners).unwrap()).await;
    for (name, expected) in [("agent", "ok"), ("count_it", "1")] {
        let result = in_time(client.call_tool(asking(name))).await.unwrap();
        assert_eq!(text(&result), expected);
    }
}

#[tokio::test]
async fn each_kind_of_output_has_its_form() {
    let step = Executor::function(
        "step",
        |_: String, ctx: Context<(), DataValue>| async move {
            let messages = vec![Message::user("a question"), Message::assistant("an answer")];
            ctx.output(DataValue::new(AgentResponse::new(messages)));
            ctx.output(DataValue::new(Message::assistant("a message")));
            ctx.output(DataValue::new(vec![Message::assistant("in a list")]));
            ctx.output(DataValue::new("a text".to_owned()));
            ctx.output(DataValue::json(json!("a text in JSON")));
            // It only looks like the answer of an agent.
            ctx.output(DataValue::json(json!({"messages": []})));
            Ok(())
        },
    );
    let flow = WorkflowBuilder::new(step.unwrap()).name("flow").build();
    let result = in_time(async { flow.unwrap().run("go".to_owned()).await }).await;
    let blocks = mcp_from_workflow(&result.unwrap()).unwrap();
    let texts: Vec<_> = blocks
        .iter()
        .map(|one| &*one.as_text().unwrap().text)
        .collect();
    let expected = [
        "an answer",
        "a message",
        "in a list",
        "a text",
        "a text in JSON",
        r#"{"messages":[]}"#,
    ];
    assert_eq!(texts, expected);
}

#[tokio::test]
async fn a_call_stops_while_the_workflow_is_made() {
    let state = WorkflowState::new("slow", std::future::pending::<Result<Workflow>>);
    let tool = WorkflowMcpTool::builder::<String>(state).build().unwrap();
    let stop = StopToken::new();
    let given = arguments(&json!({"input": "a"}));

    let run = tool.call_tool("slow", given, &stop);
    let stopper = async { stop.stop("enough") };
    let (end, ()) = in_time(async { tokio::join!(run, stopper) }).await;

    let result = serde_json::to_value(end.unwrap()).unwrap();
    assert_eq!(result["content"][0]["text"], "Error executing tool slow");
}

//! Agents in the workflow behind the agent.

use agent_framework_core::types::Message;
use agent_framework_workflows::{AgentExecutorRequest, Context, Executor, WorkflowBuilder};

use super::super::{agent, texts, whole};
use crate::agents::FakeAgent;

/// Asks the next agent, and yields a text of its own.
fn start(text: &'static str) -> Executor {
    let handler = move |messages: Vec<Message>, ctx: Context<AgentExecutorRequest, String>| async move {
        if !text.is_empty() {
            ctx.output(text.to_owned());
        }
        ctx.send(AgentExecutorRequest::new(messages));
        Ok(())
    };
    Executor::function("start_exec", handler).unwrap()
}

#[tokio::test]
async fn test_agent_executor_output_response_false_filters_streaming_events() {
    use agent_framework_workflows::Node;

    let start = start("Start output");
    let first = FakeAgent::saying("1", "agent1", "Agent1 output - should NOT appear");
    let second = FakeAgent::saying("2", "agent2", "Agent2 output - SHOULD appear");
    let build = WorkflowBuilder::new(&start)
        .edge(&start, &first)
        .edge(&first, &second);
    let build = build.output_from([Node::from(&start), Node::from(&second)]);
    let answer = whole(&agent(&build.build().unwrap()), "Test input").await;
    let expected = ["Start output", "Agent2 output - SHOULD appear"];
    assert_eq!(texts(&answer.messages), expected);
}

#[tokio::test]
async fn test_agent_executor_output_response_no_duplicate_from_workflow_output_event() {
    let start = start("");
    let mock = FakeAgent::saying("1", "agent", "Unique response text");
    let build = WorkflowBuilder::new(&start).edge(&start, &mock);
    let answer = whole(&agent(&build.build().unwrap()), "Test input").await;
    assert_eq!(texts(&answer.messages), ["Unique response text"]);
}

//! The conversation that goes from one agent to the next one.

use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_core::types::{AgentResponse, Content, FunctionCall, FunctionResult, Message};
use agent_framework_workflows::{
    AgentExecutor, AgentExecutorRequest, AgentExecutorResponse, Context, Executor, WorkflowBuilder,
};

use crate::agents::{Answer, FakeAgent, lines, said};
use crate::helpers::done;

type Line = (String, String);
type RoundTrip = Context<AgentExecutorRequest, Vec<Message>>;

/// An agent that calls a tool before it answers.
fn with_tool(id: &str, name: &str, text: &'static str) -> Arc<FakeAgent> {
    FakeAgent::new(id, name, move |_, _| {
        let call = FunctionCall::new("call_1", "get_weather", r#"{"location":"Seattle"}"#);
        let result = FunctionResult::new("call_1", vec!["Sunny, 72F".into()]);
        let mut first = Message::assistant("");
        first.contents = vec![call.into()];
        Answer::Whole(AgentResponse::new(vec![
            first,
            Message::tool(vec![result.into()]),
            Message::assistant(text),
        ]))
    })
}

fn executor(agent: &Arc<FakeAgent>) -> Executor {
    let shared: Arc<FakeAgent> = Arc::clone(agent);
    AgentExecutor::new(shared).build().unwrap()
}

/// Yields the whole conversation.
fn capture() -> Executor {
    let handler = |response: AgentExecutorResponse, ctx: Context<(), Vec<Message>>| async move {
        ctx.output(response.full_conversation);
        Ok(())
    };
    Executor::function("capture", handler).unwrap()
}

/// Runs executors one after the other, and gives the conversation at the end.
async fn conversation(executors: &[&Executor], input: &str) -> Vec<Line> {
    let capture = capture();
    let mut chain = executors.to_vec();
    chain.push(&capture);
    let build = WorkflowBuilder::new(executors[0]).chain(chain);
    let workflow = build.output_from([&capture]).build().unwrap();
    let run = workflow.run(input.to_owned());
    let result = done(run).await;
    lines(&result.outputs::<Vec<Message>>()[0])
}

#[tokio::test]
async fn test_agent_executor_populates_full_conversation_non_streaming() {
    let agent = FakeAgent::saying("agent1", "A", "agent-reply");
    let found = conversation(&[&executor(&agent)], "hello world").await;
    let expected = said(&[("user", "hello world"), ("assistant", "agent-reply")]);
    assert_eq!(found, expected);
}

#[tokio::test]
async fn test_sequential_adapter_uses_full_conversation() {
    let first = FakeAgent::saying("agent1", "A1", "A1 reply");
    let second = FakeAgent::saying("agent2", "A2", "A2 reply");
    conversation(&[&executor(&first), &executor(&second)], "hello seq").await;
    let expected = said(&[("user", "hello seq"), ("assistant", "A1 reply")]);
    assert_eq!(lines(&second.last_input()), expected);
}

#[tokio::test]
async fn test_sequential_handoff_preserves_function_call_for_non_reasoning_model() {
    let summary = "The weather in Seattle is sunny and 72F.";
    let first = with_tool("tool_history_agent", "ToolHistory", summary);
    let second = FakeAgent::saying("capture_agent", "Capture", "Captured");
    let input = "Check weather and continue";
    conversation(&[&executor(&first), &executor(&second)], input).await;
    let seen = second.last_input();
    let expected = [
        ("user", input),
        ("assistant", ""),
        ("tool", ""),
        ("assistant", summary),
    ];
    assert_eq!(lines(&seen), said(&expected));
    let kinds: Vec<&str> = seen
        .iter()
        .flat_map(|message| &message.contents)
        .map(Content::type_name)
        .collect();
    assert_eq!(kinds, ["text", "function_call", "function_result", "text"]);
}

#[tokio::test]
async fn test_agent_executor_full_conversation_round_trip_does_not_duplicate_history() {
    let agent = FakeAgent::saying("writer_agent", "", "draft reply");
    let writer = executor(&agent);
    let handler = |response: AgentExecutorResponse, ctx: RoundTrip| async move {
        let mut messages = response.full_conversation;
        if messages.len() > 2 {
            ctx.output(messages);
            return Ok(());
        }
        messages.push(Message::user("apply feedback"));
        ctx.send_to("writer_agent", AgentExecutorRequest::new(messages));
        Ok(())
    };
    let coordinator = Executor::function("round_trip_coordinator", handler).unwrap();
    let workflow = WorkflowBuilder::new(&writer)
        .output_from([&coordinator])
        .edge(&writer, &coordinator)
        .edge(&coordinator, &writer)
        .build()
        .unwrap();
    let run = workflow.run("initial prompt".to_owned());
    let result = done(run).await;
    let expected = said(&[
        ("user", "initial prompt"),
        ("assistant", "draft reply"),
        ("user", "apply feedback"),
        ("assistant", "draft reply"),
    ]);
    assert_eq!(lines(&result.outputs::<Vec<Message>>()[0]), expected);
}

#[tokio::test]
async fn test_from_response_preserves_service_session_id() {
    let first = executor(&with_tool("tool_agent2", "ToolAgent", "Done."));
    let spy = FakeAgent::saying("spy_agent2", "SpyAgent", "done");
    let session = Session::new();
    session.set_service_id(Some("resp_PREVIOUS_RUN".into()));
    let shared: Arc<FakeAgent> = Arc::clone(&spy);
    let second = AgentExecutor::new(shared)
        .session(&session)
        .build()
        .unwrap();
    let workflow = WorkflowBuilder::new(&first).edge(&first, &second).build();
    let run = workflow.unwrap().run("start".to_owned());
    done(run).await;
    let session = spy.requests()[0].session.clone().unwrap();
    assert_eq!(session.service_id(), Some("resp_PREVIOUS_RUN".into()));
}

#[tokio::test]
async fn test_with_text_preserves_full_conversation_through_custom_executor() {
    let agents = [
        FakeAgent::saying("agent1", "", "User likes sky red"),
        FakeAgent::saying("agent2", "", "User likes sky blue"),
        FakeAgent::saying("agent3", "", "User likes sky green"),
    ];
    let [first, second, third] = agents.each_ref().map(executor);
    let handler = |response: AgentExecutorResponse, ctx: Context<AgentExecutorResponse>| async move {
        ctx.send(response.with_text(response.agent_response.text().to_uppercase()));
        Ok(())
    };
    let upper = Executor::function("upper_case_executor", handler).unwrap();
    let found = conversation(&[&first, &second, &upper, &third], "").await;
    let expected = said(&[
        ("user", ""),
        ("assistant", "User likes sky red"),
        ("assistant", "USER LIKES SKY BLUE"),
        ("assistant", "User likes sky green"),
    ]);
    assert_eq!(found, expected);
}

#[test]
fn test_with_text_does_not_mutate_original() {
    let reply = Message::assistant("original reply");
    let original = AgentExecutorResponse {
        executor_id: "test_exec".to_owned(),
        agent_response: reply.clone().into(),
        full_conversation: vec![Message::user("prompt"), reply],
    };
    let new = original.with_text("transformed reply");
    assert_eq!(new.agent_response.text(), "transformed reply");
    let expected = said(&[("user", "prompt"), ("assistant", "transformed reply")]);
    assert_eq!(lines(&new.full_conversation), expected);
    assert_eq!(original.agent_response.text(), "original reply");
    assert_eq!(original.full_conversation[1].text(), "original reply");
}

#[test]
fn test_with_text_strips_multi_message_agent_turn() {
    let own = [
        Message::assistant("<tool_call>"),
        Message::tool(vec!["<result>".into()]),
        Message::assistant("actual answer"),
    ];
    let original = AgentExecutorResponse {
        executor_id: "exec".to_owned(),
        agent_response: AgentResponse::new(own.to_vec()),
        full_conversation: [&[Message::user("question")], &own[..]].concat(),
    };
    let new = original.with_text("summarised answer");
    let expected = said(&[("user", "question"), ("assistant", "summarised answer")]);
    assert_eq!(lines(&new.full_conversation), expected);
    assert_eq!(new.agent_response.text(), "summarised answer");
}

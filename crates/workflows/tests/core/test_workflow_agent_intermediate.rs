//! Python: `core/tests/workflow/test_workflow_agent_intermediate.py`.

use agent_framework_core::AgentExt as _;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ErrorKind, Message,
};
use agent_framework_workflows::{Context, Executor, WorkflowAgent, WorkflowBuilder, WorkflowData};
use serde_json::json;

use crate::helpers::soon;
use crate::test_workflow_agent::{agent, live, texts, update_texts, whole};

/// Yields this value, and goes to the next executor.
fn emit<T: WorkflowData>(value: T) -> Executor {
    let handler = move |_: Vec<Message>, ctx: Context<String, T>| {
        ctx.output(value.clone());
        ctx.send("forward".to_owned());
        async { Ok(()) }
    };
    Executor::function("emit", handler).unwrap()
}

/// The first executor yields progress when `shows`; the second one gives the output.
fn steps<T: WorkflowData, U: WorkflowData>(progress: T, output: U, shows: bool) -> WorkflowAgent {
    let first = emit(progress);
    let handler = move |_: String, ctx: Context<(), U>| {
        ctx.output(output.clone());
        async { Ok(()) }
    };
    let last = Executor::function("terminal", handler).unwrap();
    let mut build = WorkflowBuilder::new(&first)
        .edge(&first, &last)
        .output_from([&last]);
    if shows {
        build = build.intermediate_from([&first]);
    }
    agent(&build.build().unwrap())
}

fn says(progress: &str, output: &str, shows: bool) -> WorkflowAgent {
    steps(progress.to_owned(), output.to_owned(), shows)
}

fn is_text(content: &Content) -> bool {
    content.as_text().is_some()
}

#[tokio::test]
async fn test_workflow_agent_forwards_intermediate_events_without_content_rewrite() {
    let agent = says("intermediate progress", "FINAL", true);
    let (updates, _) = live(&agent, "hi").await;
    assert_eq!(update_texts(&updates), ["intermediate progress", "FINAL"]);
    let mut contents = updates.iter().flat_map(|one| &one.contents);
    assert!(contents.all(is_text));
}

#[tokio::test]
async fn test_workflow_agent_text_accessor_includes_forwarded_intermediate_text() {
    let answer = whole(&says("progress", "the-answer", true), "hi").await;
    assert_eq!(answer.text(), "progress\nthe-answer");
}

#[tokio::test]
async fn test_workflow_agent_hidden_yields_do_not_surface_non_streaming() {
    let answer = whole(&says("hidden-progress", "visible-answer", false), "hi").await;
    assert_eq!(texts(&answer.messages), ["visible-answer"]);
}

#[tokio::test]
async fn test_workflow_agent_hidden_yields_do_not_surface_streaming() {
    let agent = says("hidden-progress", "visible-answer", false);
    let (updates, _) = live(&agent, "hi").await;
    assert_eq!(update_texts(&updates), ["visible-answer"]);
}

#[tokio::test]
async fn test_workflow_agent_intermediate_message_preserves_additional_properties() {
    let message = Message::assistant("hi").with_property("tracking_id", "abc-123");
    let agent = steps(AgentResponse::from(message), "done".to_owned(), true);
    let answer = whole(&agent, "hi").await;
    assert_eq!(texts(&answer.messages), ["hi", "done"]);
    let properties = &answer.messages[0].additional_properties;
    assert_eq!(properties["tracking_id"], "abc-123");
}

#[tokio::test]
async fn test_workflow_agent_terminal_text_stays_text_not_reasoning() {
    let answer = whole(&says("", "the-answer", false), "hi").await;
    assert_eq!(answer.text(), "the-answer");
    assert!(answer.messages[0].contents.iter().all(is_text));
}

/// An update cannot be a part of an answer that is not a stream.
async fn refuses(agent: WorkflowAgent) {
    let error = soon(agent.run("hi").into_future()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert!(error.message().contains("AgentResponseUpdate"));
    // The workflow ended well, so the agent still works.
    assert_ne!(live(&agent, "hi").await.0, []);
}

#[tokio::test]
async fn test_workflow_agent_non_streaming_rejects_terminal_update() {
    let part = AgentResponseUpdate::text_part("partial");
    refuses(steps("progress".to_owned(), part, true)).await;
}

#[tokio::test]
async fn test_workflow_agent_non_streaming_rejects_intermediate_update() {
    let part = AgentResponseUpdate::text_part("partial");
    refuses(steps(part, "FINAL".to_owned(), true)).await;
}

#[tokio::test]
async fn test_workflow_agent_streaming_update_payloads_preserve_classification() {
    let progress = AgentResponseUpdate::text_part("intermediate-chunk");
    let output = AgentResponseUpdate::text_part("terminal-chunk");
    let (updates, _) = live(&steps(progress, output, true), "hi").await;
    let expected = ["intermediate-chunk", "terminal-chunk"];
    assert_eq!(update_texts(&updates), expected);
    let mut contents = updates.iter().flat_map(|one| &one.contents);
    assert!(contents.all(is_text));
}

/// Tells things about its own work, and yields one output.
fn orchestrator() -> WorkflowAgent {
    let handler = |_: Vec<Message>, ctx: Context<(), String>| async move {
        ctx.emit("group_chat", json!({"orchestrator": "details"}));
        ctx.emit("handoff_sent", json!({"target": "agent_b"}));
        ctx.emit("magentic_orchestrator", json!({"plan": "..."}));
        ctx.output("FINAL".to_owned());
        Ok(())
    };
    let executor = Executor::function("emit", handler).unwrap();
    agent(&WorkflowBuilder::new(&executor).build().unwrap())
}

#[tokio::test]
async fn test_workflow_agent_drops_orchestration_internal_events() {
    let answer = whole(&orchestrator(), "hi").await;
    assert_eq!(texts(&answer.messages), ["FINAL"]);
}

#[tokio::test]
async fn test_workflow_agent_drops_orchestration_internal_events_streaming() {
    let (updates, _) = live(&orchestrator(), "hi").await;
    assert_eq!(update_texts(&updates), ["FINAL"]);
}

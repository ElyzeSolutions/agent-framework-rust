//! Who speaks, and when the chat ends.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Message};
use agent_framework_orchestrations::{AgentManager, GroupChatBuilder};
use agent_framework_testkit::{ScriptedAgent, in_time};
use agent_framework_workflows::WorkflowEvent;
use serde_json::json;

use super::{LIMIT, TERMINATED, alone, manager_agent};
use crate::common::{done, echo, outputs, pairs, streamed};

/// True after two answers of the agent.
fn two_answers(messages: &[Message]) -> bool {
    let is_answer = |one: &&Message| one.author_name.as_deref() == Some("agent");
    messages.iter().filter(is_answer).count() >= 2
}

fn ends_with(text: &str) -> Vec<(String, String)> {
    pairs(&[("group_chat_orchestrator", text)])
}

#[tokio::test]
async fn test_max_rounds_enforcement() {
    let workflow = alone().max_rounds(2).build().unwrap();
    assert_eq!(workflow.name(), "GroupChat");
    let events = streamed(workflow.run("test task".to_owned())).await;
    assert_eq!(outputs(&events), ends_with(LIMIT));
}

#[tokio::test]
async fn test_termination_condition_halts_conversation() {
    let workflow = alone().termination_condition(two_answers).build().unwrap();
    let events = streamed(workflow.run("test task".to_owned())).await;
    assert_eq!(outputs(&events), ends_with(TERMINATED));
}

#[tokio::test]
async fn test_termination_yields_update_in_streaming() {
    let builder = alone().termination_condition_future(|messages| async move {
        tokio::task::yield_now().await;
        Ok(two_answers(&messages))
    });
    let events = streamed(builder.build().unwrap().run("test task".to_owned())).await;
    let events = events.iter();
    let mut updates = events.filter_map(WorkflowEvent::output::<AgentResponseUpdate>);
    assert_eq!(updates.next().unwrap().text(), TERMINATED);
    assert!(updates.next().is_none());
}

#[tokio::test]
async fn test_termination_yields_response_in_non_streaming() {
    let workflow = alone().termination_condition(two_answers).build().unwrap();
    let result = done(workflow.run("test task".to_owned())).await;
    let answers = result.outputs::<AgentResponse>();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].text(), TERMINATED);
}

#[tokio::test]
async fn test_max_rounds_yields_update_in_streaming() {
    let workflow = alone().max_rounds(2).build().unwrap();
    let events = streamed(workflow.run("test task".to_owned())).await;
    let events = events.iter();
    let mut updates = events.filter_map(WorkflowEvent::output::<AgentResponseUpdate>);
    assert_eq!(updates.next_back().unwrap().text(), LIMIT);
}

#[tokio::test]
async fn test_termination_condition_agent_manager_finalizes() {
    let spoke = |one: &Message| one.author_name.as_deref() == Some("agent");
    let builder = GroupChatBuilder::new([echo("agent")])
        .termination_condition(move |messages| messages.iter().any(spoke))
        .manager_agent(manager_agent());
    let events = streamed(builder.build().unwrap().run("test task".to_owned())).await;
    assert_eq!(outputs(&events), pairs(&[("manager_agent", TERMINATED)]));
}

#[tokio::test]
async fn test_unknown_participant_error() {
    let builder = GroupChatBuilder::new([echo("agent")]);
    let builder = builder.select(|_| async { Ok("unknown_agent".to_owned()) });
    let run = builder.build().unwrap().run("test task".to_owned());
    let error = in_time(run).await.unwrap_err();
    let expected = "Selection function returned unknown participant 'unknown_agent'";
    assert!(error.message().contains(expected), "{error}");
}

/// Names these speakers, and then ends the chat.
fn naming(speakers: &'static [&'static str]) -> Arc<ScriptedAgent> {
    ScriptedAgent::new("scripted_manager", move |run, _| {
        let output = match speakers.get(run - 1) {
            Some(name) => json!({"terminate": false, "reason": "delegate", "next_speaker": name}),
            None => json!({"terminate": true, "reason": "done", "final_message": "scripted final"}),
        };
        output.to_string()
    })
}

#[tokio::test]
async fn test_agent_manager_unknown_participant_error() {
    let builder = GroupChatBuilder::new([echo("writer")]).manager_agent(naming(&["Writer"]));
    let run = builder.build().unwrap().run("test task".to_owned());
    let error = in_time(run).await.unwrap_err();
    assert!(
        error.message().contains("unknown participant 'Writer'"),
        "{error}"
    );
}

#[tokio::test]
async fn test_agent_manager_retries_after_unknown_participant() {
    let manager = naming(&["Writer", "writer"]);
    let agent = Arc::clone(&manager);
    let builder = GroupChatBuilder::new([echo("writer")]).manager(move || {
        let agent: Arc<ScriptedAgent> = Arc::clone(&agent);
        AgentManager::new(agent).retries(1)
    });
    let result = done(builder.build().unwrap().run("test task".to_owned())).await;
    let answers = result.outputs::<AgentResponse>();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].text(), "scripted final");
    let inputs = manager.inputs();
    assert!(inputs[1][0].contains("unknown participant 'Writer'"));
    assert_eq!(inputs[2][0], "writer reply");
}

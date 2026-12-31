//! `test_group_chat.py`

mod agent_manager;
mod conversation;
mod manager_choice;
mod parsing;
mod persons;
mod storage;
mod test_group_chat_builder;
mod test_group_chat_workflow;

use std::sync::Arc;

use agent_framework_core::AgentExt as _;
use agent_framework_core::types::Message;
use agent_framework_orchestrations::{GroupChatBuilder, GroupChatState};
use agent_framework_testkit::{ScriptedAgent, in_time};
use agent_framework_workflows::BoxError;

use crate::common::{echo, outputs, pairs, streamed};

const LIMIT: &str = "The group chat has reached the maximum number of rounds.";
const TERMINATED: &str = "The group chat has reached its termination condition.";

/// Gives each participant one turn, and then the first one always.
pub async fn each_once(state: GroupChatState) -> Result<String, BoxError> {
    let place = state.current_round;
    let next = state
        .participants
        .get(place)
        .unwrap_or(&state.participants[0]);
    Ok(next.name.clone())
}

async fn always_agent(_: GroupChatState) -> Result<String, BoxError> {
    Ok("agent".to_owned())
}

/// The agent "agent" and nobody else, always at work.
fn alone() -> GroupChatBuilder {
    GroupChatBuilder::new([echo("agent")]).select(always_agent)
}

fn two() -> GroupChatBuilder {
    let builder = GroupChatBuilder::new([echo("alpha"), echo("beta")]).max_rounds(2);
    builder.select(each_once).orchestrator_name("manager")
}

/// Chooses the agent "agent" one time, and then ends the chat.
fn manager_agent() -> Arc<ScriptedAgent> {
    ScriptedAgent::new("manager_agent", |run, _| match run {
        1 => {
            r#"{"terminate": false, "reason": "Selecting agent", "next_speaker": "agent", "final_message": null}"#
        }
        _ => {
            r#"{"terminate": true, "reason": "Task complete", "next_speaker": null, "final_message": "agent manager final"}"#
        }
    })
}

#[tokio::test]
async fn test_group_chat_builder_basic_flow() {
    let workflow = two().build().unwrap();
    let events = streamed(workflow.run("coordinate task".to_owned())).await;
    let outputs = outputs(&events);
    assert_eq!(outputs, pairs(&[("group_chat_orchestrator", LIMIT)]));
    let author = events.iter().find_map(|event| {
        let update = event.output::<agent_framework_core::types::AgentResponseUpdate>()?;
        update.author_name
    });
    assert_eq!(author.unwrap(), "manager");
}

#[test]
fn test_group_chat_builder_uses_stable_default_and_custom_name() {
    assert_eq!(alone().build().unwrap().name(), "GroupChat");
    let own = alone().name("custom-group-chat").build().unwrap();
    assert_eq!(own.name(), "custom-group-chat");
}

#[tokio::test]
async fn test_group_chat_as_agent_accepts_conversation() {
    let workflow = two().build().unwrap();
    let agent = workflow
        .as_agent()
        .name("group-chat-agent")
        .build()
        .unwrap();
    let conversation = vec![
        Message::user("kickoff").with_author("user"),
        Message::assistant("noted").with_author("alpha"),
    ];
    let answer = in_time(agent.run(conversation)).await.unwrap();
    assert_eq!(answer.text(), LIMIT);
}

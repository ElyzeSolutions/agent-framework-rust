//! `test_sequential.py`: which messages the next agent gets.

use std::sync::Arc;

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_orchestrations::SequentialBuilder;
use agent_framework_testkit::ScriptedAgent;

use crate::common::{echo, outputs, pairs, streamed};
use crate::helpers::lines;

/// Runs agents with these settings, and gives them back.
async fn run(
    count: usize,
    change: fn(SequentialBuilder) -> SequentialBuilder,
) -> Vec<Arc<ScriptedAgent>> {
    let agents: Vec<_> = (1..=count).map(|one| echo(&format!("A{one}"))).collect();
    let workflow = change(SequentialBuilder::new(&agents)).build().unwrap();
    streamed(workflow.run("hello".to_owned())).await;
    agents
}

#[tokio::test]
async fn test_sequential_handoff_forwards_user_multimodal_content() {
    let inspector = ScriptedAgent::new("Inspector", |_, request| {
        let contents = request.input.iter().flat_map(|one| &one.contents);
        let uris = contents.filter_map(Content::as_media);
        let uris: Vec<_> = uris.map(|one| one.uri.clone()).collect();
        uris.join(" ")
    });
    let workflow = SequentialBuilder::new([echo("A1"), inspector]);
    let address = "https://example.com/screenshot.png";
    let request = Message::new(
        Role::USER,
        vec![
            Content::text("Please review this screenshot."),
            Content::uri(address, Some("image/png")).unwrap(),
        ],
    );
    let events = streamed(workflow.build().unwrap().run(request)).await;
    assert_eq!(outputs(&events), pairs(&[("Inspector", address)]));
}

#[tokio::test]
async fn test_chain_only_agent_responses_false_passes_full_conversation() {
    let agents = run(2, |builder| builder).await;
    let expected = pairs(&[("user", "hello"), ("assistant", "A1 reply")]);
    assert_eq!(lines(&agents[1].last_input()), expected);
}

#[tokio::test]
async fn test_chain_only_agent_responses_true_passes_only_agent_messages() {
    let agents = run(2, SequentialBuilder::last_answer_only).await;
    let expected = pairs(&[("assistant", "A1 reply")]);
    assert_eq!(lines(&agents[1].last_input()), expected);
}

#[tokio::test]
async fn test_chain_only_agent_responses_three_agents() {
    let agents = run(3, SequentialBuilder::last_answer_only).await;
    let expected = pairs(&[("assistant", "A1 reply")]);
    assert_eq!(lines(&agents[1].last_input()), expected);
    let expected = pairs(&[("assistant", "A2 reply")]);
    assert_eq!(lines(&agents[2].last_input()), expected);
}

/// A builder without the setting adds no message, also for the first agent.
#[tokio::test]
async fn test_sequential_builder_ensure_trailing_user_turn_defaults_to_false() {
    let agents = run(1, |builder| builder).await;
    assert_eq!(lines(&agents[0].last_input()), pairs(&[("user", "hello")]));
    let agents = run(3, |builder| builder).await;
    assert_eq!(agents[2].last_input().last().unwrap().role, Role::ASSISTANT);
}

#[tokio::test]
async fn test_sequential_ensure_trailing_user_turn_disabled_second_agent_sees_assistant_ending() {
    let agents = run(2, |builder| builder).await;
    let seen = agents[1].last_input();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].role, Role::ASSISTANT);
    assert_eq!(seen[1].text(), "A1 reply");
}

#[tokio::test]
async fn test_sequential_ensure_trailing_user_enabled_appends_synthetic_user_message() {
    let agents = run(2, SequentialBuilder::user_turn_last).await;
    let seen = lines(&agents[1].last_input());
    assert_eq!(seen.len(), 3);
    let expected = pairs(&[("user", "hello"), ("assistant", "A1 reply")]);
    assert_eq!(seen[..2], expected);
    assert_eq!(seen[2].0, "user");
}

#[tokio::test]
async fn test_sequential_ensure_trailing_user_turn_combined_with_chain_only_agent_responses() {
    let agents = run(2, |builder| builder.last_answer_only().user_turn_last()).await;
    let seen = lines(&agents[1].last_input());
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[..1], pairs(&[("assistant", "A1 reply")]));
    assert_eq!(seen[1].0, "user");
}

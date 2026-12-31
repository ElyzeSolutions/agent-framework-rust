//! Agents that go on alone, and the end of a conversation.

use agent_framework_core::types::{Message, Role};
use agent_framework_orchestrations::{AutonomousMode, HandoffBuilder};
use agent_framework_testkit::{FakeClient, say};
use agent_framework_workflows::WorkflowEvent;

use crate::handoff::{asks, gives, pair, received, run, team};

const USUAL: &str = "User did not respond. Continue assisting autonomously.";

/// A model that never gives the conversation away.
fn talks(name: &str) -> FakeClient {
    FakeClient::new((1..=20).map(|n| say(format!("{name} {n}"))))
}

/// The prompts of a user in the last request, without the first message.
fn prompts(client: &FakeClient) -> Vec<String> {
    let last = received(client, client.calls() - 1);
    let users = last.iter().filter(|one| one.role == Role::USER);
    users.skip(1).map(Message::text).collect()
}

#[tokio::test]
async fn handoffs_autonomous_mode_iterates_until_handoff_async() {
    let first = FakeClient::new([
        say("iteration 1").into(),
        say("iteration 2").into(),
        gives("agentB", "call1"),
    ]);
    let second = FakeClient::new([say("B final")]);
    let builder = team([("agentA", &first), ("agentB", &second)]);
    let mode = AutonomousMode::new().only(["agentA"]);
    let events = run(&builder.autonomous_mode(mode), "go").await;
    assert_eq!(asks(&events), pair("agentB", "B final"));
    assert_eq!(first.calls(), 3);
    assert_eq!(prompts(&first), [USUAL, USUAL]);
}

#[tokio::test]
async fn handoffs_autonomous_mode_uses_custom_continuation_prompt_async() {
    const CUSTOM: &str = "Keep going, please.";
    let (first, second) = (talks("A"), talks("B"));
    let builder = team([("agentA", &first), ("agentB", &second)]);
    let mode = AutonomousMode::new().turn_limit(2).prompt(CUSTOM);
    let events = run(&builder.autonomous_mode(mode), "go").await;
    assert_eq!(asks(&events), pair("agentA", "A 3"));
    assert_eq!((first.calls(), second.calls()), (3, 0));
    assert_eq!(prompts(&first), [CUSTOM, CUSTOM]);
}

#[tokio::test]
async fn handoffs_autonomous_mode_applies_overrides_only_to_enabled_participants_async() {
    const COORDINATOR: &str = "Continue coordinating.";
    const USUAL: &str = "Continue with the specialist task.";
    for (all, calls) in [(false, 1), (true, 3)] {
        let coordinator = FakeClient::new([
            say("Preparing handoff").into(),
            gives("specialist", "transfer"),
        ]);
        let specialist = talks("Specialist");
        let builder = team([("coordinator", &coordinator), ("specialist", &specialist)]);
        let mode = AutonomousMode::new().turn_limit(2).prompt(USUAL);
        let mut mode = mode.prompt_of("coordinator", COORDINATOR);
        if !all {
            mode = mode.only(["coordinator"]);
        }
        run(&builder.autonomous_mode(mode), "Start").await;
        assert_eq!((coordinator.calls(), specialist.calls()), (2, calls));
        assert_eq!(prompts(&coordinator), [COORDINATOR]);
        assert_eq!(prompts(&specialist), vec![USUAL; calls - 1]);
    }
}

/// Runs agents that never stop alone. Gives the number of the calls.
async fn runs_until_the_end(end: impl Fn(HandoffBuilder) -> HandoffBuilder) -> usize {
    let first = talks("response");
    let builder = team([("agentA", &first), ("agentB", &talks("B"))]);
    let builder = builder.autonomous_mode(AutonomousMode::new().turn_limit(10));
    let events = run(&end(builder), "go").await;
    let asks = |event: &WorkflowEvent| matches!(event, WorkflowEvent::Request(_));
    assert!(!events.iter().any(asks));
    first.calls()
}

#[tokio::test]
async fn handoffs_sync_termination_condition_ends_autonomous_loop_async() {
    let calls = runs_until_the_end(|builder| {
        builder.termination_condition(|all| all.iter().any(|one| one.text() == "response 2"))
    });
    assert_eq!(calls.await, 2);
}

#[tokio::test]
async fn handoffs_async_termination_condition_ends_autonomous_loop_async() {
    let calls = runs_until_the_end(|builder| {
        builder.termination_condition_future(|all| async move {
            tokio::task::yield_now().await;
            Ok(all.iter().any(|one| one.text() == "response 3"))
        })
    });
    assert_eq!(calls.await, 3);
}

//! Mistakes in the settings.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Error;
use agent_framework_orchestrations::GroupChatBuilder;
use agent_framework_testkit::{FakeClient, ScriptedAgent};

use super::{always_agent, manager_agent};
use crate::common::echo;

fn assert_refused(builder: &GroupChatBuilder, expected: &str) {
    let error: Error = builder.build().unwrap_err();
    assert!(error.message().contains(expected), "{error}");
}

fn of(agents: &[Arc<ScriptedAgent>]) -> GroupChatBuilder {
    GroupChatBuilder::new(agents)
}

#[test]
fn test_build_without_manager_raises_error() {
    assert_refused(&of(&[echo("test")]), "No orchestrator has been configured.");
}

#[test]
fn test_build_without_participants_raises_error() {
    of(&[]).build().unwrap_err();
}

#[test]
fn test_duplicate_manager_configuration_raises_error() {
    let builder = of(&[echo("test")]).select(always_agent);
    assert_refused(&builder.manager_agent(manager_agent()), "Exactly one of");
}

#[test]
fn test_empty_participants_raises_error() {
    let builder = of(&[]).select(always_agent);
    assert_refused(&builder, "participants cannot be empty");
}

#[test]
fn test_duplicate_participant_names_raises_error() {
    let builder = of(&[echo("test"), echo("test")]).select(always_agent);
    assert_refused(&builder, "Duplicate participant name 'test'");
}

#[test]
fn test_agent_without_name_raises_error() {
    let agent = ChatAgent::builder(FakeClient::default()).build();
    let builder = GroupChatBuilder::new([Arc::new(agent.unwrap())]).select(always_agent);
    assert_refused(&builder, "must have a non-empty name");
}

#[test]
fn test_empty_participant_name_raises_error() {
    let builder = of(&[echo("")]).select(always_agent);
    assert_refused(&builder, "must have a non-empty name");
}

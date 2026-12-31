//! The tests of .NET that no Python test covers.
#![cfg(test)]

#[path = "../common/mod.rs"]
#[expect(dead_code, unused_imports, reason = "the other tests use more of it")]
mod common;
mod feature_usage_activation_tests;
mod microsoft_copilot_agent_tests;
mod tool_execution_event_projection_tests;

use agent_framework_core::AgentExt;
use agent_framework_core::types::AgentResponseUpdate;
use agent_framework_testkit::in_time;
use serde_json::Value;

use common::{FakeCopilot, idle, stream};

/// The only part that this event becomes, from the agent with the id `catalog`.
async fn part_of(event: Value) -> AgentResponseUpdate {
    let fake = FakeCopilot::saying([event, idle()]);
    let agent = fake.builder().id("catalog").build().unwrap();
    let (mut parts, _) = in_time(stream(agent.run("Hello"))).await.unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].contents.len(), 1);
    parts.remove(0)
}

//! Tests that Microsoft does not have.
#![cfg(test)]

#[path = "../support/mod.rs"]
mod support;

mod ends;
mod once;
mod people;
mod routes;
mod whole;
mod workflows;

use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_foundry_hosting::{AgentSource, MemoryStateStores};
use agent_framework_foundry_hosting_invocations::InvocationsHost;

/// A container. All containers with the same state are one service.
fn container(agent: impl Agent + 'static, state: &MemoryStateStores) -> InvocationsHost {
    let source = AgentSource::new(agent).unwrap();
    InvocationsHost::new(source).state(Arc::new(state.clone()))
}

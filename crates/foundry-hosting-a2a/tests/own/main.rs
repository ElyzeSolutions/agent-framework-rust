//! Tests that Microsoft does not have.
#![cfg(test)]

#[path = "../support/mod.rs"]
mod support;

mod cancels;
mod ends;
mod once;
mod one_agent;
mod people;
mod routes;
mod store;
mod whole;
mod workflows;

use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_foundry_hosting::StateStores;

use support::{Caller, host};

/// A container in the service. All containers with the same state are one service.
fn container(agent: impl Agent + 'static, state: &(impl StateStores + Clone + 'static)) -> Caller {
    Caller::hosted(host(agent).state(Arc::new(state.clone())))
}

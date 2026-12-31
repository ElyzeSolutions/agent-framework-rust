//! One turn from the request to the answer.

mod agents;
mod routes;
mod snapshots;
mod state;

use agent_framework_core::Session;
use agent_framework_testkit::ScriptedAgent;

/// The session that this run got.
fn session(agent: &ScriptedAgent, run: usize) -> Session {
    agent.requests()[run].session.clone().unwrap()
}

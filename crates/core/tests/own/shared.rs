//! An agent behind a pointer is still this agent.

use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_testkit::check_passes_on;

#[test]
fn a_pointer_to_an_agent_hides_nothing() {
    check_passes_on(|agent| agent);
    check_passes_on(|agent| -> Box<dyn Agent> { Box::new(agent) });
    check_passes_on(Arc::new);
}

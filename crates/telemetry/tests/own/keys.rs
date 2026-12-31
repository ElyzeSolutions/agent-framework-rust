//! An agent with a log says the same about itself as the agent below it.

use agent_framework_telemetry::LoggedAgent;
use agent_framework_testkit::check_passes_on;

#[test]
fn a_host_finds_all_facts_of_the_agent_below() {
    check_passes_on(LoggedAgent::from_shared);
}

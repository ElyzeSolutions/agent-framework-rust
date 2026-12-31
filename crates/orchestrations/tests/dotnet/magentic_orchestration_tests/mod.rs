//! `MagenticOrchestrationTests.cs`

mod plan_review;
mod progress;
mod team_work;

use agent_framework_orchestrations::MagenticBuilder;
use agent_framework_testkit::ScriptedAgent;

#[test]
fn empty_team_build_throws() {
    let builder = MagenticBuilder::new([] as [std::sync::Arc<ScriptedAgent>; 0]);
    let builder = builder.manager_agent(ScriptedAgent::saying("Manager", "Facts"));
    let error = builder.build().unwrap_err();
    assert!(error.message().contains("participant"), "{error}");
}

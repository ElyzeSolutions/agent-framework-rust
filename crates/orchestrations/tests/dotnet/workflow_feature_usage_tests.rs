//! The class `WorkflowFeatureUsageTests` in `WorkflowBuilderTests.cs`

use agent_framework_core::telemetry::{FreshProcess, features};
use agent_framework_core::types::Result;
use agent_framework_orchestrations::{
    ConcurrentBuilder, GroupChatBuilder, MagenticBuilder, RoundRobinManager, SequentialBuilder,
    StandardMagenticManager,
};
use agent_framework_testkit::FakeClient;
use agent_framework_workflows::Workflow;

use crate::handoff::team;
use crate::helpers::double_echo;

#[test]
fn build_marks_only_the_activated_workflow_feature() {
    type Build = Box<dyn Fn() -> Result<Workflow>>;
    let sequential = SequentialBuilder::new([double_echo("sequential")]);
    let concurrent = ConcurrentBuilder::new([double_echo("concurrent")]);
    let group = GroupChatBuilder::new([double_echo("group-chat")]).manager(RoundRobinManager::new);
    let manager = || StandardMagenticManager::new(double_echo("magentic-manager"));
    let magentic = MagenticBuilder::new([double_echo("magentic-agent")]).manager(manager);
    let client = FakeClient::default();
    let handoff = team([("coordinator", &client), ("specialist", &client)]);
    let all: [(u8, Build); 5] = [
        (
            features::ORCHESTRATION_SEQUENTIAL,
            Box::new(move || sequential.build()),
        ),
        (
            features::ORCHESTRATION_CONCURRENT,
            Box::new(move || concurrent.build()),
        ),
        (
            features::ORCHESTRATION_GROUP_CHAT,
            Box::new(move || group.build()),
        ),
        (
            features::ORCHESTRATION_MAGENTIC,
            Box::new(move || magentic.build()),
        ),
        (
            features::ORCHESTRATION_HANDOFF,
            Box::new(move || handoff.build()),
        ),
    ];
    for (feature, build) in all {
        let process = FreshProcess::start();
        assert_eq!(process.token(), None);
        build().unwrap();
        let only = 1_u128 << feature;
        assert_eq!(process.token(), Some(format!("v1.{only:x}")));
    }
}

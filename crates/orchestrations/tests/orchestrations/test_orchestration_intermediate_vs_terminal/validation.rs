//! Mistakes in the choice of the outputs, the same for all builders.

use agent_framework_core::types::Result;
use agent_framework_orchestrations::{
    ConcurrentBuilder, GroupChatBuilder, MagenticBuilder, SequentialBuilder,
};
use agent_framework_workflows::Workflow;

use super::handoff::two;
use crate::common::echo;
use crate::test_group_chat::each_once;
use crate::test_magentic::FakeManager;

/// Builds each orchestration with one mistake.
macro_rules! build_all {
    ($builder:ident => $change:expr) => {{
        let agents = [echo("alpha"), echo("beta")];
        let all: Vec<Result<Workflow>> = vec![
            {
                let $builder = SequentialBuilder::new(&agents);
                $change.build()
            },
            {
                let $builder = ConcurrentBuilder::new(&agents);
                $change.build()
            },
            {
                let $builder = GroupChatBuilder::new(&agents).select(each_once);
                $change.build()
            },
            {
                let $builder = MagenticBuilder::new(&agents).manager(FakeManager::satisfied);
                $change.build()
            },
            {
                let $builder = two();
                $change.build()
            },
        ];
        all
    }};
}

fn check(all: Vec<Result<Workflow>>, expected: &str) {
    for result in all {
        let error = result.unwrap_err();
        assert!(error.message().contains(expected), "{error}");
    }
}

/// Python also refuses the text `all_other` for outputs. Here no method can say it.
#[test]
fn test_participant_output_config_validation() {
    const NONE: [&str; 0] = [];
    let empty = build_all!(builder => builder.output_from(NONE).intermediate_from(NONE));
    check(empty, "cannot both be empty");
    let twice = build_all!(builder => builder.output_from(["alpha", "alpha"]));
    check(twice, "Duplicate output participant");
    let both = build_all!(builder => builder.output_from(["alpha"]).intermediate_from(["alpha"]));
    check(both, "cannot be both output");
    let missing = build_all!(builder => builder.output_from(["missing"]));
    check(missing, "Unknown output participant");
}

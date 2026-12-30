//! Facts about tools and the limits of a run, as a program outside of the crate sets them.
//!
//! This file has no list of all fields. So it compiles also after a new field.

use std::num::NonZeroU32;
use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{
    RunLimits, Tool, ToolContext, ToolEffect, ToolGroup, ToolRunner, ToolSpec, ToolVisibility,
};
use serde_json::json;

fn files() -> Tool {
    let run = async |_: JsonMap, _: ToolContext| "a.txt";
    Tool::with_schema("files", "Lists the files.", json!({"type": "object"}), run)
}

#[test]
fn a_tool_without_facts_says_that_nobody_knows_its_effect() {
    let tool = files();
    let spec = tool.spec();
    assert_eq!(spec.effect, ToolEffect::Unknown);
    assert_eq!(spec.visibility, ToolVisibility::Always);
    assert_eq!((&spec.group, spec.result_limit), (&None, None));
}

#[test]
fn a_program_sets_facts_without_a_list_of_all_fields() {
    let limit = NonZeroU32::new(500).unwrap();
    let tool = files()
        .with_group(ToolGroup::new("disk", "Reads the disk."))
        .deferred()
        .with_effect(ToolEffect::ReadOnly)
        .with_result_limit(limit);
    let spec = tool.spec();
    assert_eq!(spec.group.as_ref().unwrap().name, "disk");
    assert_eq!(spec.visibility, ToolVisibility::Deferred);
    assert_eq!(spec.effect, ToolEffect::ReadOnly);
    assert_eq!(spec.result_limit, Some(limit));

    let mut spec = ToolSpec::new("ask", "Asks the person.", json!({"type": "object"}));
    spec.effect = ToolEffect::Changes;
    let tool = Tool::from_parts(spec, ToolRunner::Host);
    assert_eq!(tool.spec().effect, ToolEffect::Changes);
}

#[test]
fn a_program_sets_limits_without_a_list_of_all_fields() {
    let limits = RunLimits::default()
        .with_model_calls(5)
        .with_tool_calls(NonZeroU32::MIN)
        .exact()
        .with_time(Duration::from_secs(9))
        .with_failed_batches(1);
    assert_eq!((limits.model_calls, limits.failed_batches), (5, 1));
    assert_eq!(
        (limits.tool_calls, limits.is_exact),
        (Some(NonZeroU32::MIN), true)
    );
    assert_eq!(limits.time, Some(Duration::from_secs(9)));
}

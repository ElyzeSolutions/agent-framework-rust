//! The list of the tools of a run.

use agent_framework_core::{LiveTools, Tool};
use agent_framework_testkit::tool;

fn plain(name: &str) -> Tool {
    tool(name, &["x"], |_| String::new())
}

fn live_names(tools: &LiveTools) -> Vec<String> {
    tools
        .snapshot()
        .iter()
        .map(|tool| tool.name().to_owned())
        .collect()
}

#[test]
fn test_add_tools_duplicate_same_object_is_noop() {
    let dup = plain("dup");
    let tools = LiveTools::new(vec![dup.clone()]);
    tools.add(&[dup]).unwrap();
    assert_eq!(live_names(&tools), ["dup"]);
}

#[test]
fn test_add_tools_duplicate_name_different_object_raises() {
    let tools = LiveTools::new(vec![plain("dup")]);
    assert!(tools.add(&[plain("dup")]).is_err());
}

#[test]
fn test_add_tools_batch_with_duplicate_is_atomic() {
    let existing = plain("existing");
    let tools = LiveTools::new(vec![existing.clone()]);
    assert!(tools.add(&[plain("fresh"), plain("existing")]).is_err());
    let left = tools.snapshot();
    assert_eq!(left.len(), 1);
    assert!(left[0].is_same(&existing));
}

#[test]
fn test_remove_tools_by_name_and_object() {
    let (a, b) = (plain("a"), plain("b"));
    let tools = LiveTools::new(vec![a, b.clone()]);
    tools.remove(&["a"]);
    assert_eq!(live_names(&tools), ["b"]);
    tools.remove(&[b.name()]);
    assert_eq!(live_names(&tools), [""; 0]);
}

#[test]
fn test_remove_tools_unknown_name_is_noop() {
    let tools = LiveTools::new(vec![plain("a")]);
    tools.remove(&["nonexistent"]);
    assert_eq!(live_names(&tools), ["a"]);
}

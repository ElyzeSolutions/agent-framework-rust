use agent_framework_ag_ui::run_tools;
use agent_framework_core::Tool;

use super::support::*;

fn tools(names: &[&str]) -> Vec<Tool> {
    names
        .iter()
        .map(|name| Tool::declaration(*name, "", json!({})))
        .collect()
}

/// A tool that needs an approval.
fn guarded(name: &str) -> Tool {
    tools(&[name]).remove(0).needs_approval()
}

#[test]
fn test_merge_tools_filters_duplicates() {
    raises(
        run_tools(&tools(&["a", "b"]), &tools(&["b", "c"])),
        "Duplicate tool name 'b'",
    );
}

#[test]
fn test_merge_tools_no_client_tools() {
    assert!(run_tools(&tools(&["a"]), &[]).unwrap().is_none());
}

#[test]
fn test_merge_tools_all_duplicates() {
    raises(
        run_tools(&tools(&["a", "b"]), &tools(&["a", "b"])),
        "Duplicate tool name 'a'",
    );
}

#[test]
fn test_merge_tools_empty_server() {
    let result = run_tools(&[], &tools(&["a", "b"])).unwrap().unwrap();
    assert_eq!(result.len(), 2);
}

#[test]
fn test_merge_tools_with_approval_tools_no_client() {
    let result = run_tools(&[guarded("write_doc")], &[]).unwrap().unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].name(), "write_doc");
}

#[test]
fn test_merge_tools_with_approval_tools_all_duplicates() {
    raises(
        run_tools(&[guarded("write_doc")], &tools(&["write_doc"])),
        "Duplicate tool name 'write_doc'",
    );
}

//! The warning about tools with a security property.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolContext};
use agent_framework_testkit::{Logs, tool};
use serde_json::{Value, json};

use crate::common::with_tools;
use crate::helpers::idle;

const TEXT: &str = "FIDES is not supported with CodeAct providers.";

fn labelled(name: &str, key: &str, value: Value) -> Tool {
    plain(name).with_property(key, value)
}

fn plain(name: &str) -> Tool {
    tool(name, &[], |_| String::new())
}

fn warnings(logs: &Logs) -> Vec<String> {
    let mut lines = logs.warnings();
    lines.retain(|line| line.contains(TEXT));
    lines
}

#[tokio::test]
async fn test_codeact_warns_for_fides_tool_metadata() {
    for (key, value) in [
        ("source_integrity", json!("untrusted")),
        ("confidentiality", json!("private")),
        ("max_allowed_confidentiality", json!("public")),
        ("max_allowed_confidentiality", json!(null)),
        ("accepts_untrusted", json!(false)),
        ("standing_guidance", json!([])),
        ("agent_framework.security.principals", json!([])),
        ("_agent_framework_internal_security_tool", json!({})),
        ("_mcp_server_ifc_policy", json!("restrict")),
        ("_mcp_trust_server_ifc", json!(false)),
    ] {
        for is_later in [false, true] {
            let tool = labelled("annotated_tool", key, value.clone());
            let logs = Logs::start();
            let tools = if is_later { vec![] } else { vec![tool.clone()] };
            let provider = idle(with_tools(tools));
            if is_later {
                provider.add_tools([tool.clone()]);
            }
            let lines = warnings(&logs);
            assert_eq!(lines.len(), 1, "{key}");
            assert!(lines[0].contains("annotated_tool"));
            assert!(provider.tools()[0].is_same(&tool));
            assert_eq!((tool.call_count(), tool.failure_count()), (0, 0));
        }
    }
}

#[test]
fn test_codeact_does_not_warn_for_unannotated_tools() {
    for tool in [
        plain("plain_tool"),
        labelled("plain_tool", "custom_property", json!(false)),
    ] {
        let logs = Logs::start();
        let provider = idle(with_tools(vec![tool.clone()]));
        assert_eq!(warnings(&logs), [""; 0]);
        assert!(provider.tools()[0].is_same(&tool));
    }
}

#[test]
fn test_codeact_does_not_repeat_fides_warning_for_unrelated_registration() {
    let labelled = labelled("annotated_tool", "source_integrity", json!("untrusted"));
    let provider = idle(with_tools(vec![labelled.clone()]));
    let logs = Logs::start();
    let plain = plain("plain_tool");
    provider.add_tools([plain.clone()]);
    // The same tool again says nothing new.
    provider.add_tools([labelled.clone()]);
    assert_eq!(warnings(&logs), [""; 0]);
    let tools = provider.tools();
    assert!(tools[0].is_same(&plain) && tools[1].is_same(&labelled));
}

#[test]
fn test_codeact_warns_once_for_annotated_tool_replacement() {
    let provider = idle(with_tools(vec![plain("shared")]));
    let logs = Logs::start();
    let other = labelled("shared", "accepts_untrusted", json!(false));
    provider.add_tools([other.clone()]);
    let lines = warnings(&logs);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("shared"));
    let tools = provider.tools();
    assert!(tools.len() == 1 && tools[0].is_same(&other));
}

#[test]
fn test_run_snapshot_does_not_repeat_unchanged_fides_warning() {
    let tool = labelled("annotated_tool", "source_integrity", json!("untrusted"));
    let provider = idle(with_tools(vec![tool]));
    let logs = Logs::start();
    let _ = (provider.tool(), provider.tool());
    assert_eq!(warnings(&logs), [""; 0]);
}

#[tokio::test]
async fn test_fides_warning_cache_pruned_on_tool_removal() {
    let tool = labelled("first", "source_integrity", json!("untrusted"));
    let provider = idle(with_tools(vec![tool.clone()]));
    provider.remove_tool("first");
    let logs = Logs::start();
    provider.add_tools([tool.clone()]);
    assert_eq!(warnings(&logs).len(), 1);
    // The label changes nothing for a direct call.
    let context = ToolContext::default();
    tool.invoke(JsonMap::new(), context).await.unwrap();
}

#[test]
fn test_fides_warning_cache_pruned_on_clear() {
    let tool = labelled("first", "source_integrity", json!("untrusted"));
    let provider = idle(with_tools(vec![tool.clone()]));
    provider.clear_tools();
    let logs = Logs::start();
    provider.add_tools([tool]);
    assert_eq!(warnings(&logs).len(), 1);
}

#[test]
fn test_fides_warning_cache_pruned_on_replacement() {
    let label = |value: &str| labelled("first", "source_integrity", json!(value));
    let (one, other) = (label("untrusted"), label("trusted"));
    let provider = idle(with_tools(vec![one.clone()]));
    let logs = Logs::start();
    provider.add_tools([other]);
    provider.add_tools([one]);
    assert_eq!(warnings(&logs).len(), 2);
}

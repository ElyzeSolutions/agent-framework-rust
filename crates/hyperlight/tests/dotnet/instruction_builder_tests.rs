//! `InstructionBuilderTests.cs`

use agent_framework_core::{DescriptionFormat, ParameterFormat, Tool};
use agent_framework_hyperlight::parts::{describe, instructions};
use agent_framework_hyperlight::{AllowedDomain, FileMount};

use crate::common::compute;

fn text(tools: &[Tool], mounts: &[FileMount], domains: &[AllowedDomain]) -> String {
    let format = DescriptionFormat::All(ParameterFormat::Compact);
    describe(tools, !mounts.is_empty(), mounts, domains, &format)
}

#[test]
fn build_context_instructions_hidden_tools_mentions_call_tool() {
    let text = instructions(false, false);
    assert!(text.contains("execute_code") && text.contains("call_tool"));
    assert!(text.contains("are not exposed separately"));
}

#[test]
fn build_execute_code_description_with_no_extras_returns_base_blurb_only() {
    // The text of Python says it when something is missing.
    let text = text(&[], &[], &[]);
    assert!(text.starts_with("Execute Python in an isolated Hyperlight sandbox."));
    assert!(text.contains("- No tools are currently registered inside the sandbox."));
    assert!(text.contains("Filesystem access is unavailable"));
    assert!(text.contains("Outbound network access is unavailable"));
}

#[test]
fn build_execute_code_description_with_tools_includes_tool_names() {
    let tool = compute().change(|spec| spec.description = "fetch docs".to_owned());
    let text = text(&[tool], &[], &[]);
    assert!(text.contains("call_tool"));
    assert!(text.contains("- `compute`: fetch docs"));
}

#[test]
fn build_execute_code_description_with_filesystem_includes_sandbox_paths_only() {
    let mount = FileMount::new("Cargo.toml", "/input/data.csv").unwrap();
    let host = mount.host_path().to_str().unwrap().to_owned();
    let text = text(&[], &[mount], &[]);
    assert!(text.contains("Filesystem access is enabled."));
    assert!(text.contains("- `/input/data.csv`"));
    assert!(!text.contains(&host) && !text.contains("Cargo.toml"));
}

#[test]
fn build_execute_code_description_with_allowed_domains_includes_network_section() {
    let domain = AllowedDomain::new("https://api.github.com").unwrap();
    let domain = domain.with_methods(["GET", "POST"]).unwrap();
    let text = text(&[], &[], &[domain]);
    let line = "Outbound network access is allowed only for these configured targets:\n- `api.github.com`: GET, POST.";
    assert!(text.contains(line), "{text}");
}

//! The settings of the tool.

use std::path::Path;

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use agent_framework_hyperlight::parts::normalize_mount_path;
use agent_framework_hyperlight::{
    AllowedDomain, FileMount, HyperlightError, HyperlightOptions, execute_code,
};
use serde_json::{Value, json};

use crate::common::{compute, execute, numbers, provider, turn_of, with_time, with_tools};
use crate::helpers::{idle, usual};

pub fn dangerous_compute() -> Tool {
    numbers("dangerous_compute", |a, b| a * b).needs_approval()
}

fn domain(target: &str, methods: &[&str]) -> AllowedDomain {
    let domain = AllowedDomain::new(target).unwrap();
    domain.with_methods(methods).unwrap()
}

#[test]
fn test_execute_code_tool_updates_approval_with_managed_tools() {
    let provider = idle(with_tools(vec![compute()]));
    assert!(!provider.tool().spec().needs_approval);
    provider.add_tools([dangerous_compute()]);
    assert!(provider.tool().spec().needs_approval);
}

#[tokio::test]
async fn test_execute_code_additional_properties_are_isolated_across_run_snapshots() {
    let principals = json!([{"tenant_id": "tenant-a", "user_id": "user-a"}]);
    let key = "agent_framework.security.principals";
    let properties = JsonMap::from_iter([
        ("source_integrity".to_owned(), "untrusted".into()),
        ("confidentiality".to_owned(), "user_identity".into()),
        (key.to_owned(), principals.clone()),
    ]);
    let options = || HyperlightOptions {
        additional_properties: properties.clone(),
        ..HyperlightOptions::default()
    };
    let provider = idle(options());
    let turn = turn_of(&provider).await;
    let alone = execute_code(usual().sandboxes(), options()).unwrap();
    // A changed copy of one tool does not reach the next one.
    let changed = provider.tool().with_property(key, "changed");
    assert_eq!(changed.spec().additional_properties[key], "changed");
    for tool in [&provider.tool(), &turn.tools[0], &alone] {
        let known = &tool.spec().additional_properties;
        assert_eq!(known["source_integrity"], "untrusted");
        assert_eq!(known[key], principals);
    }
}

#[test]
fn test_execute_code_tool_replaces_tools_with_the_same_name() {
    let provider = idle(with_tools(vec![compute()]));
    let replacement = numbers("compute", |a, b| a - b).needs_approval();
    provider.add_tools([replacement.clone()]);
    let tools = provider.tools();
    assert_eq!(tools.len(), 1);
    assert!(tools[0].is_same(&replacement));
    assert!(provider.tool().spec().needs_approval);
}

#[test]
fn test_execute_code_tool_accepts_string_and_tuple_file_mounts_without_mode_flags() {
    // Tests run in the folder of the crate.
    let provider = idle(HyperlightOptions::default());
    provider.add_file_mounts([
        FileMount::new("Cargo.toml", "Cargo.toml").unwrap(),
        FileMount::new("src/lib.rs", "data/lib.rs").unwrap(),
    ]);
    let real = |path: &str| Path::new(path).canonicalize().unwrap();
    let mounts = provider.file_mounts();
    assert_eq!(mounts.len(), 2);
    assert_eq!(mounts[0].host_path(), real("Cargo.toml"));
    assert_eq!(mounts[0].mount_path(), "/input/Cargo.toml");
    assert_eq!(mounts[1].host_path(), real("src/lib.rs"));
    assert_eq!(mounts[1].mount_path(), "/input/data/lib.rs");
}

#[test]
fn test_execute_code_tool_allowed_domains_use_structured_entries_and_replace_by_target() {
    let provider = idle(HyperlightOptions::default());
    provider.add_allowed_domains([
        AllowedDomain::new("https://api.example.com/v1").unwrap(),
        domain("github.com", &["get"]),
    ]);
    provider.add_allowed_domains([
        domain("api.example.com", &["post", "get"]),
        domain("github.com", &["head", "get"]),
    ]);
    let domains = provider.allowed_domains();
    let domains: Vec<_> = domains
        .iter()
        .map(|domain| (domain.target(), domain.methods().unwrap().join(" ")))
        .collect();
    let expected = [
        ("api.example.com", "GET POST".to_owned()),
        ("github.com", "GET HEAD".to_owned()),
    ];
    assert_eq!(domains, expected);
}

#[test]
fn test_execute_code_tool_normalizers_reject_invalid_inputs() {
    let assert_wrong = |error: HyperlightError, part: &str| {
        assert!(matches!(error, HyperlightError::Options(_)));
        assert!(error.to_string().contains(part), "{error}");
    };
    let target = |text: &str| AllowedDomain::new(text).unwrap_err();
    assert_wrong(target(" "), "must not be empty");
    assert_wrong(target("https://"), "Could not normalize");
    let host = AllowedDomain::new("example.com").unwrap();
    assert_eq!(host.methods(), None);
    let methods = |methods: &[&str]| host.clone().with_methods(methods).unwrap_err();
    assert_wrong(methods(&[" "]), "must not be empty");
    assert_wrong(methods(&[]), "must not be empty when provided");

    let mount = |path: &str| normalize_mount_path(path).unwrap_err();
    assert_wrong(mount(" "), "must not be empty");
    assert_wrong(mount("/input/../escape"), "must stay within /input");
    assert_wrong(
        mount("/input"),
        "must point to a concrete path under /input",
    );
    for path in [
        "//tmp/escape",
        "///tmp/escape",
        r"C:\temp\a.txt",
        "C:/temp/a.txt",
        r"C:temp\a.txt",
        r"\\server\share\a.txt",
        "/tmp/escape",
        "/input/C:/temp/a.txt",
        "input/C:/temp/a.txt",
    ] {
        assert_wrong(mount(path), "must be a relative path under /input");
    }
    for path in [
        "input/.. /escape.txt",
        "/input/.. /escape.txt",
        r"input\.. \escape.txt",
    ] {
        assert_wrong(mount(path), "must stay within /input");
    }
}

#[test]
fn test_execute_code_tool_normalizer_keeps_relative_mount_paths() {
    for (path, expected) in [
        ("input/file.txt", "file.txt"),
        ("/input/file.txt", "file.txt"),
        ("./input/nested/file.txt", "nested/file.txt"),
    ] {
        assert_eq!(normalize_mount_path(path).unwrap(), expected);
    }
}

#[test]
fn test_execution_timeout_requires_a_positive_finite_number() {
    let options = || with_time(0, HyperlightOptions::default());
    let sandboxes = usual().sandboxes();
    let error = execute_code(sandboxes.clone(), options()).unwrap_err();
    assert!(error.to_string().contains("execution_time"));
    let error = agent_framework_hyperlight::HyperlightCodeActProvider::new(sandboxes, options());
    assert!(error.unwrap_err().to_string().contains("execution_time"));
}

#[tokio::test]
async fn test_provider_captures_execution_timeout_without_changing_sandbox_identity() {
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let limited = provider(&sandboxes, with_time(250, HyperlightOptions::default()));
    let turn = turn_of(&limited).await;
    let state: Value = turn.session.get("hyperlight_codeact").unwrap().unwrap();
    assert_eq!(state["execution_timeout_seconds"], 0.25);
    execute(&turn.tools[0], "None").await;
    let other = provider(&sandboxes, HyperlightOptions::default());
    execute(&other.tool(), "None").await;
    assert_eq!(fake.setups().len(), 1);
}

#[test]
fn test_provider_delegates_file_mounts_and_allowed_domains_to_internal_tool() {
    let folder = tempfile::tempdir().unwrap();
    let provider = idle(HyperlightOptions::default());
    let mount = FileMount::new(folder.path(), "reports/output.txt").unwrap();
    provider.add_file_mounts([mount.clone()]);
    assert_eq!(provider.file_mounts(), std::slice::from_ref(&mount));
    let real = folder.path().canonicalize().unwrap();
    assert_eq!(mount.host_path(), real);
    assert_eq!(mount.mount_path(), "/input/reports/output.txt");
    assert!(provider.remove_file_mount("/input/reports/output.txt"));
    assert!(!provider.remove_file_mount("/input/reports/output.txt"));
    assert_eq!(provider.file_mounts(), []);
    provider.add_file_mounts([mount]);
    provider.clear_file_mounts();
    assert_eq!(provider.file_mounts(), []);

    let api = domain("api.example.com", &["get"]);
    let github = AllowedDomain::new("github.com").unwrap();
    provider.add_allowed_domains([api.clone(), github.clone()]);
    assert_eq!(provider.allowed_domains(), [api.clone(), github]);
    assert!(provider.remove_allowed_domain("github.com"));
    assert!(!provider.remove_allowed_domain("github.com"));
    assert_eq!(provider.allowed_domains(), [api]);
    provider.clear_allowed_domains();
    assert_eq!(provider.allowed_domains(), []);
}

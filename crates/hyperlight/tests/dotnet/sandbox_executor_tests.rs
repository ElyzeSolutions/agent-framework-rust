//! `SandboxExecutorTests.cs`. .NET compares a hash of the settings. Here the number of started sandboxes shows whether two runs share one.

use std::path::Path;

use agent_framework_core::{ToolContext, ToolError};
use agent_framework_hyperlight::{
    AllowedDomain, FileMount, HyperlightLimits, HyperlightOptions, SandboxLimits,
};

use crate::common::{
    Fake, compute, execute, numbers, provider, said, texts, try_execute, with_tools,
};

/// Whether two runs with these settings use the same sandbox.
async fn share(one: HyperlightOptions, other: HyperlightOptions) -> bool {
    let fake = Fake::new(|_, _| Ok(said("")));
    let sandboxes = fake.sandboxes();
    for options in [one, other] {
        execute(&provider(&sandboxes, options).tool(), "code").await;
    }
    fake.setups().len() == 1
}

fn with_mounts(file_mounts: Vec<FileMount>) -> HyperlightOptions {
    HyperlightOptions {
        file_mounts,
        ..HyperlightOptions::default()
    }
}

fn with_domains(allowed_domains: Vec<AllowedDomain>) -> HyperlightOptions {
    HyperlightOptions {
        allowed_domains,
        ..HyperlightOptions::default()
    }
}

fn mount(host: &Path, path: &str) -> FileMount {
    std::fs::create_dir_all(host).unwrap();
    FileMount::new(host, path).unwrap()
}

fn domain(target: &str, methods: &[&str]) -> AllowedDomain {
    let domain = AllowedDomain::new(target).unwrap();
    domain.with_methods(methods).unwrap()
}

#[tokio::test]
async fn execute_async_preserves_cancellation_async() {
    let fake = Fake::new(|_, _| Ok(said("")));
    let tool = provider(&fake.sandboxes(), HyperlightOptions::default()).tool();
    let context = ToolContext::default();
    context.stop.stop("enough");
    let result = try_execute(&tool, "code", context).await;
    assert!(matches!(result, Err(ToolError::Failed(_))), "{result:?}");
    assert!(fake.setups().is_empty());
}

#[tokio::test]
async fn fingerprint_different_tool_sets_different_fingerprints() {
    let one = with_tools(vec![compute()]);
    let two = with_tools(vec![compute(), numbers("b", |a, _| a)]);
    assert!(!share(one, two).await);
}

#[tokio::test]
async fn fingerprint_order_insensitive_on_tools() {
    let (a, b) = (numbers("a", |a, _| a), numbers("b", |_, b| b));
    let one = with_tools(vec![a.clone(), b.clone()]);
    assert!(share(one, with_tools(vec![b, a])).await);
}

#[tokio::test]
async fn fingerprint_structured_tool_names_different_fingerprints() {
    let named =
        |names: &[&str]| with_tools(names.iter().map(|name| numbers(name, |a, _| a)).collect());
    assert!(!share(named(&["a|b"]), named(&["a", "b"])).await);
}

#[tokio::test]
async fn fingerprint_different_mounts_different_fingerprints() {
    let folder = tempfile::tempdir().unwrap();
    let mounts = vec![mount(&folder.path().join("a"), "/input/a")];
    assert!(!share(HyperlightOptions::default(), with_mounts(mounts)).await);
}

#[cfg(unix)]
#[tokio::test]
async fn fingerprint_structured_mount_paths_different_fingerprints() {
    let folder = tempfile::tempdir().unwrap();
    let joined = vec![mount(&folder.path().join("b|c->d"), "a")];
    let separate = vec![
        mount(&folder.path().join("b"), "a"),
        mount(&folder.path().join("d"), "c"),
    ];
    assert!(!share(with_mounts(joined), with_mounts(separate)).await);
}

#[cfg(unix)]
#[tokio::test]
async fn fingerprint_distinct_mount_path_components_different_fingerprints() {
    let folder = tempfile::tempdir().unwrap();
    let one = vec![mount(&folder.path().join("b->c"), "a")];
    let other = vec![mount(&folder.path().join("c"), "a->b")];
    assert!(!share(with_mounts(one), with_mounts(other)).await);
}

#[tokio::test]
async fn fingerprint_different_allowed_domains_different_fingerprints() {
    let named = |target: &str| with_domains(vec![AllowedDomain::new(target).unwrap()]);
    assert!(!share(named("https://a"), named("https://b")).await);
}

#[test]
fn fingerprint_distinct_domain_target_and_method_different_fingerprints() {
    // A host has no path, and a method is a word. So the two can never look like each other.
    assert_eq!(domain("https://a/b", &["GET"]).target(), "a");
    let host = AllowedDomain::new("https://a").unwrap();
    host.with_methods(["b/GET"]).unwrap_err();
}

#[test]
fn fingerprint_structured_domain_methods_different_fingerprints() {
    let host = AllowedDomain::new("https://a").unwrap();
    host.with_methods(["GET,POST"]).unwrap_err();
}

#[test]
fn fingerprint_structured_allowed_domains_different_fingerprints() {
    let host = AllowedDomain::new("a").unwrap();
    host.with_methods(["GET|b/POST"]).unwrap_err();
    AllowedDomain::new("a|b").unwrap_err();
}

#[tokio::test]
async fn fingerprint_order_insensitive_on_mounts_domains_and_methods() {
    let folder = tempfile::tempdir().unwrap();
    let mounts = [
        mount(&folder.path().join("a"), "/input/a"),
        mount(&folder.path().join("b"), "/input/b"),
    ];
    let one = HyperlightOptions {
        file_mounts: mounts.to_vec(),
        ..with_domains(vec![
            domain("https://a", &["POST", "GET"]),
            domain("https://b", &["DELETE"]),
        ])
    };
    let other = HyperlightOptions {
        file_mounts: mounts.iter().rev().cloned().collect(),
        ..with_domains(vec![
            domain("https://b", &["DELETE"]),
            domain("https://a", &["GET", "POST"]),
        ])
    };
    assert!(share(one, other).await);
}

#[tokio::test]
async fn fingerprint_different_sandbox_options_different_fingerprints() {
    let with = |heap_bytes, stack_bytes| HyperlightOptions {
        limits: HyperlightLimits {
            sandbox: SandboxLimits {
                heap_bytes,
                stack_bytes,
                ..SandboxLimits::default()
            },
            ..HyperlightLimits::default()
        },
        ..HyperlightOptions::default()
    };
    assert!(!share(with(None, None), with(Some(20 << 20), None)).await);
    assert!(!share(with(None, None), with(None, Some(10 << 20))).await);
    // What the code learns about an error is decided outside of the sandbox.
    let detailed = HyperlightOptions {
        detailed_errors: true,
        ..HyperlightOptions::default()
    };
    assert!(share(with(None, None), detailed).await);
}

#[tokio::test]
async fn run_snapshot_captures_mutable_inputs() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(|_, _| Ok(said("ok")));
    let sandboxes = fake.sandboxes();
    let options = HyperlightOptions {
        file_mounts: vec![mount(&folder.path().join("host"), "host")],
        ..with_tools(vec![compute()])
    };
    let provider = provider(&sandboxes, options);
    provider.add_allowed_domains([domain("https://example.com", &["GET"])]);
    let tool = provider.tool();
    provider.clear_tools();
    provider.clear_file_mounts();
    provider.clear_allowed_domains();
    assert_eq!(texts(&execute(&tool, "code").await), ["ok"]);
    let setup = &fake.setups()[0];
    assert_eq!(setup.tools, ["compute"]);
    assert_eq!(setup.domains, [domain("example.com", &["get"])]);
    assert!(setup.input.as_ref().unwrap().join("host").is_dir());
}

#[tokio::test]
async fn fingerprint_different_host_input_directory_different_fingerprints() {
    let folder = tempfile::tempdir().unwrap();
    let options = HyperlightOptions {
        workspace_root: Some(folder.path().to_owned()),
        ..HyperlightOptions::default()
    };
    assert!(!share(HyperlightOptions::default(), options).await);
}

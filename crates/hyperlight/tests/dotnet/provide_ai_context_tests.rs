//! `ProvideAIContextTests.cs`. .NET compares a hash of the settings. Here the number of started sandboxes shows whether a run needs a new one.

use agent_framework_core::Tool;
use agent_framework_hyperlight::{
    AllowedDomain, CodeActApproval, FileMount, HyperlightCodeActProvider, HyperlightOptions,
};

use crate::common::{Fake, compute, execute, numbers, provider, said, turn_of};

fn fake() -> Fake {
    Fake::new(|_, _| Ok(said("")))
}

async fn tool_of(provider: &HyperlightCodeActProvider) -> Tool {
    turn_of(provider).await.tools[0].clone()
}

/// How many sandboxes started after a run with the settings of now.
async fn count(fake: &Fake, provider: &HyperlightCodeActProvider) -> usize {
    execute(&tool_of(provider).await, "code").await;
    fake.setups().len()
}

#[tokio::test]
async fn provide_ai_context_async_always_require_wraps_in_approval_required_async() {
    let options = HyperlightOptions {
        approval: CodeActApproval::Always,
        ..HyperlightOptions::default()
    };
    let provider = provider(&fake().sandboxes(), options);
    assert!(tool_of(&provider).await.spec().needs_approval);
}

#[tokio::test]
async fn provide_ai_context_async_never_require_with_approval_tool_wraps_in_approval_required_async()
 {
    let provider = provider(&fake().sandboxes(), HyperlightOptions::default());
    provider.add_tools([compute().needs_approval()]);
    assert!(tool_of(&provider).await.spec().needs_approval);
}

#[tokio::test]
async fn provide_ai_context_async_captures_snapshot_mutations_after_do_not_affect_description_async()
 {
    let provider = provider(&fake().sandboxes(), HyperlightOptions::default());
    provider.add_tools([numbers("first_tool", |a, _| a)]);
    let tool = tool_of(&provider).await;
    provider.add_tools([numbers("second_tool", |a, _| a)]);
    let text = &tool.spec().description;
    assert!(text.contains("first_tool") && !text.contains("second_tool"));
}

#[tokio::test]
async fn provide_ai_context_async_tool_add_remove_and_clear_change_snapshot_fingerprint_async() {
    let fake = fake();
    let sandboxes = fake.sandboxes();
    let provider = provider(&sandboxes, HyperlightOptions::default());
    let (first, second) = (compute(), numbers("second", |a, _| a));
    assert_eq!(count(&fake, &provider).await, 1);
    provider.add_tools([first.clone()]);
    assert_eq!(count(&fake, &provider).await, 2);
    // The sandbox without tools is still there.
    provider.remove_tool("compute");
    assert_eq!(count(&fake, &provider).await, 2);
    provider.add_tools([first, second]);
    assert_eq!(count(&fake, &provider).await, 3);
    provider.clear_tools();
    assert_eq!(count(&fake, &provider).await, 3);
    let tools: Vec<_> = fake.setups().into_iter().map(|setup| setup.tools).collect();
    assert_eq!(tools, [vec![], vec!["compute"], vec!["compute", "second"]]);
}

#[tokio::test]
async fn provide_ai_context_async_file_mount_add_replace_remove_and_clear_change_snapshot_fingerprint_async()
 {
    let folder = tempfile::tempdir().unwrap();
    let mount = |name: &str, path: &str| {
        let host = folder.path().join(name);
        std::fs::create_dir_all(&host).unwrap();
        FileMount::new(host, path).unwrap()
    };
    let fake = fake();
    let sandboxes = fake.sandboxes();
    let provider = provider(&sandboxes, HyperlightOptions::default());
    assert_eq!(count(&fake, &provider).await, 1);
    provider.add_file_mounts([mount("one", "/input/data")]);
    assert_eq!(count(&fake, &provider).await, 2);
    provider.add_file_mounts([mount("two", "/input/data")]);
    assert_eq!(count(&fake, &provider).await, 3);
    provider.remove_file_mount("/input/data");
    assert_eq!(count(&fake, &provider).await, 3);
    provider.add_file_mounts([mount("three", "/input/other")]);
    assert_eq!(count(&fake, &provider).await, 4);
    provider.clear_file_mounts();
    assert_eq!(count(&fake, &provider).await, 4);
    let setups = fake.setups();
    let has_files: Vec<_> = setups.iter().map(|setup| setup.output.is_some()).collect();
    assert_eq!(has_files, [false, true, true, true]);
}

#[tokio::test]
async fn provide_ai_context_async_allowed_domain_add_replace_remove_and_clear_change_snapshot_fingerprint_async()
 {
    let domain = |target: &str, method: &str| {
        let domain = AllowedDomain::new(target).unwrap();
        domain.with_methods([method]).unwrap()
    };
    let fake = fake();
    let sandboxes = fake.sandboxes();
    let provider = provider(&sandboxes, HyperlightOptions::default());
    assert_eq!(count(&fake, &provider).await, 1);
    provider.add_allowed_domains([domain("https://example.com", "GET")]);
    assert_eq!(count(&fake, &provider).await, 2);
    provider.add_allowed_domains([domain("https://example.com", "POST")]);
    assert_eq!(count(&fake, &provider).await, 3);
    provider.remove_allowed_domain("https://example.com");
    assert_eq!(count(&fake, &provider).await, 3);
    provider.add_allowed_domains([AllowedDomain::new("https://example.org").unwrap()]);
    assert_eq!(count(&fake, &provider).await, 4);
    provider.clear_allowed_domains();
    assert_eq!(count(&fake, &provider).await, 4);
    // After the end of a rule, the code has no network again.
    assert_eq!(fake.setups()[0].domains, []);
}

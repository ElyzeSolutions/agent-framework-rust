//! `HyperlightCodeActProviderTests.cs`

use agent_framework_core::ContextProvider as _;
use agent_framework_hyperlight::{
    AllowedDomain, FileMount, HyperlightCodeActProvider, HyperlightOptions,
};

use crate::common::{Fake, compute, details, execute, numbers, provider, said, with_tools};

fn new(options: HyperlightOptions) -> HyperlightCodeActProvider {
    provider(&Fake::new(|_, _| Ok(said(""))).sandboxes(), options)
}

#[test]
fn ctor_null_options_uses_defaults() {
    let provider = new(HyperlightOptions::default());
    assert!(provider.tools().is_empty());
    assert_eq!(provider.file_mounts(), []);
    assert_eq!(provider.allowed_domains(), []);
    assert_eq!(provider.id(), "hyperlight_codeact");
}

#[test]
fn state_keys_is_fixed_single_key() {
    // Two providers for one agent need two names.
    let provider = new(HyperlightOptions::default());
    assert_eq!(provider.id(), HyperlightCodeActProvider::ID);
    assert_eq!(provider.with_id("second").id(), "second");
}

#[test]
fn tools_remove_and_clear_work() {
    let provider = new(HyperlightOptions::default());
    provider.add_tools([compute(), numbers("other", |a, _| a)]);
    assert!(provider.remove_tool("compute"));
    let tools = provider.tools();
    assert_eq!((tools.len(), tools[0].name()), (1, "other"));
    provider.clear_tools();
    assert!(provider.tools().is_empty());
}

#[test]
fn file_mounts_crud_replace_by_mount_path() {
    let mount = |host: &str, path: &str| FileMount::new(host, path).unwrap();
    let provider = new(HyperlightOptions::default());
    let (new, other) = (mount("src", "/input/a"), mount("src", "/input/b"));
    provider.add_file_mounts([mount("Cargo.toml", "/input/a"), other.clone()]);
    provider.add_file_mounts([new.clone()]);
    assert_eq!(provider.file_mounts(), [new, other]);
    assert!(provider.remove_file_mount("/input/a"));
    assert_eq!(provider.file_mounts().len(), 1);
    provider.clear_file_mounts();
    assert_eq!(provider.file_mounts(), []);
}

#[test]
fn ctor_seeds_from_options() {
    let provider = new(HyperlightOptions {
        file_mounts: vec![FileMount::new("src", "m").unwrap()],
        allowed_domains: vec![AllowedDomain::new("https://a").unwrap()],
        ..with_tools(vec![compute()])
    });
    assert_eq!(provider.tools().len(), 1);
    assert_eq!(provider.file_mounts().len(), 1);
    assert_eq!(provider.allowed_domains().len(), 1);
}

#[tokio::test]
async fn dispose_is_idempotent_and_blocks_further_add_tools() {
    // The provider itself has nothing to close. Without its sandboxes, no tool can run code.
    let fake = Fake::new(|_, _| Ok(said("")));
    let sandboxes = fake.sandboxes();
    let provider = provider(&sandboxes, HyperlightOptions::default());
    sandboxes.close().await;
    sandboxes.clone().close().await;
    provider.add_tools([compute()]);
    let contents = execute(&provider.tool(), "code").await;
    assert!(details(&contents).unwrap().contains("closed"));
    assert!(fake.setups().is_empty());
}

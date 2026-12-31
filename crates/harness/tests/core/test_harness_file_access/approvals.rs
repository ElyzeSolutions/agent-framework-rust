//! Which tools need a person, and the rules that approve them.

use agent_framework_core::Session;
use agent_framework_core::types::FunctionCall;
use agent_framework_harness::FileAccessProvider;

use super::memory;
use crate::support::turn;

const READ: [&str; 4] = FileAccessProvider::READ_TOOLS;
const WRITE: [&str; 4] = FileAccessProvider::WRITE_TOOLS;

/// The tools that read and the ones that write need an approval, or not.
async fn check(provider: FileAccessProvider, read: bool, write: bool) {
    let turn = turn(&provider, &Session::with_id("session-1")).await;
    assert_eq!(turn.tools.len(), 8);
    for tool in &turn.tools {
        let expected = if READ.contains(&tool.name()) {
            read
        } else {
            write
        };
        assert_eq!(tool.spec().needs_approval, expected, "{}", tool.name());
    }
}

fn local(name: &str) -> FunctionCall {
    FunctionCall {
        call_id: "c1".to_owned(),
        name: name.to_owned(),
        ..FunctionCall::default()
    }
}

fn hosted(name: &str) -> FunctionCall {
    FunctionCall {
        hosted: true,
        ..local(name)
    }
}

#[tokio::test]
async fn test_file_access_provider_all_tools_require_approval() {
    check(FileAccessProvider::new(memory()), true, true).await;
}

#[tokio::test]
async fn test_file_access_provider_approval_opt_outs() {
    let provider = || FileAccessProvider::new(memory());
    check(provider().without_read_approval(), false, true).await;
    check(provider().without_write_approval(), true, false).await;
    let both = provider().without_read_approval().without_write_approval();
    check(both, false, false).await;
}

#[test]
fn test_read_only_tools_auto_approval_rule() {
    let rule = FileAccessProvider::new(memory()).read_rule();
    for name in READ {
        assert!(rule(&local(name)));
        assert!(!rule(&hosted(name)));
    }
    for name in WRITE.into_iter().chain(["some_other_tool"]) {
        assert!(!rule(&local(name)));
    }
}

#[test]
fn test_prefixed_provider_read_only_auto_approval_rule() {
    let provider = FileAccessProvider::new(memory()).with_tool_prefix("spec");
    let rule = provider.read_rule();
    assert!(rule(&local("spec_file_access_read")));
    assert!(!rule(&local("file_access_read")));
    assert!(!rule(&local("spec_file_access_write")));
    assert!(!rule(&hosted("spec_file_access_read")));
}

#[test]
fn test_all_tools_auto_approval_rule() {
    let rule = FileAccessProvider::new(memory()).all_rule();
    for name in [READ, WRITE].concat() {
        assert!(rule(&local(name)));
        assert!(!rule(&hosted(name)));
    }
    assert!(!rule(&local("some_other_tool")));
}

#[test]
fn test_prefixed_provider_all_tools_auto_approval_rule() {
    let provider = FileAccessProvider::new(memory()).with_tool_prefix("spec");
    let rule = provider.all_rule();
    for name in [READ, WRITE].concat() {
        let with_prefix = format!("spec_{name}");
        assert!(rule(&local(&with_prefix)));
        assert!(!rule(&local(name)));
        assert!(!rule(&hosted(&with_prefix)));
    }
}

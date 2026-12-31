//! Which tools need the yes of a person, and which ones the model sees.

use agent_framework_core::Tool;
use agent_framework_mcp::{ApprovalLists, ApprovalRule, McpServer, Notice};

use super::{remote, settle, tools};
use crate::support::fake::{FakeServer, prompt, tool};
use crate::support::names;
use crate::support::record::Recorder;

/// The names of the tools that need an approval.
fn gated(tools: &[Tool]) -> Vec<&str> {
    let gated = tools.iter().filter(|tool| tool.spec().needs_approval);
    gated.map(Tool::name).collect()
}

/// The tools that need an approval, of these.
async fn gated_of<const N: usize>(
    names: [&str; N],
    approval: impl Into<ApprovalRule>,
) -> Vec<String> {
    let fake = FakeServer::new().with_tools(names.map(tool));
    let server = fake.builder().approval(approval).build().unwrap();
    gated(&tools(&server).await)
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn lists() -> ApprovalLists {
    ApprovalLists::new()
}

#[tokio::test]
async fn test_mcp_tool_approval_mode() {
    let both = || lists().always(["tool_one"]).never(["tool_two"]);
    let cases: [(ApprovalRule, &[&str]); 7] = [
        (ApprovalRule::Always, &["tool_one", "tool_two"]),
        (ApprovalRule::Never, &[]),
        (both().default_needs_approval(false).into(), &["tool_one"]),
        (lists().always(["tool_one"]).into(), &["tool_one"]),
        (
            lists()
                .default_needs_approval(true)
                .never(["tool_one"])
                .into(),
            &["tool_two"],
        ),
        (
            lists()
                .default_needs_approval(false)
                .always(["tool_one"])
                .into(),
            &["tool_one"],
        ),
        (
            lists().default_needs_approval(true).into(),
            &["tool_one", "tool_two"],
        ),
    ];
    for (approval, expected) in cases {
        let text = format!("{approval:?}");
        assert_eq!(
            gated_of(["tool_one", "tool_two"], approval).await,
            expected,
            "{text}"
        );
    }
}

#[tokio::test]
async fn test_mcp_tool_approval_mode_returns_none_for_unmatched_names() {
    let approval = lists().always(["tool_one"]).never(["tool_two"]);
    assert!(gated_of(["tool_three"], approval).await.is_empty());
}

#[tokio::test]
async fn test_mcp_tool_approval_default_applies_to_names_in_neither_list() {
    let cases = [
        (lists().always(["tool_one"]), false),
        (lists(), false),
        (lists().default_needs_approval(true), true),
        (lists().default_needs_approval(false), false),
        (
            lists().default_needs_approval(true).never(["tool_one"]),
            true,
        ),
        (
            lists().default_needs_approval(false).always(["tool_one"]),
            false,
        ),
    ];
    for (approval, expected) in cases {
        let text = format!("{approval:?}");
        assert_eq!(
            !gated_of(["tool_three"], approval).await.is_empty(),
            expected,
            "{text}"
        );
    }
}

#[tokio::test]
async fn test_mcp_tool_approval_lists_take_precedence_over_default() {
    let one = ["tool_one"];
    let cases = [
        (lists().default_needs_approval(true).never(one), false),
        (lists().default_needs_approval(false).always(one), true),
        (
            lists().default_needs_approval(false).always(one).never(one),
            true,
        ),
    ];
    for (approval, expected) in cases {
        let text = format!("{approval:?}");
        assert_eq!(
            !gated_of(one, approval).await.is_empty(),
            expected,
            "{text}"
        );
    }
}

/// The warnings when a server with this approval is built.
fn warnings_of(approval: impl Into<ApprovalRule>) -> Vec<String> {
    let (recorder, _guard) = Recorder::start();
    let server = McpServer::http("docs", "https://example.com/mcp");
    server.approval(approval).build().unwrap();
    recorder.warnings()
}

#[test]
fn test_mcp_tool_warns_when_never_list_has_no_default() {
    let cases = [
        lists().never(["tool_one"]),
        lists().never([] as [&str; 0]),
        lists().always(["tool_one"]).never(["tool_two"]),
    ];
    for approval in cases {
        let warnings = warnings_of(approval);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("have no default"), "{warnings:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn test_mcp_tool_approval_warning_is_not_repeated_during_discovery() {
    let (recorder, _guard) = Recorder::start();
    let fake = FakeServer::new().with_tools([tool("search_docs"), tool("delete_records")]);
    fake.set_prompts([prompt("summarize")]);
    let server = fake
        .builder()
        .approval(lists().never(["search_docs"]))
        .build()
        .unwrap();
    assert_eq!(recorder.warnings().len(), 1);
    tools(&server).await;
    fake.tell(Notice::ToolsChanged);
    settle().await;
    assert_eq!(recorder.warnings().len(), 1);
    let list = tools(&server).await;
    assert_eq!(names(&list), ["search_docs", "delete_records", "summarize"]);
    assert!(gated(&list).is_empty());
}

#[test]
fn test_mcp_tool_does_not_warn_when_approval_fallback_is_explicit_or_unused() {
    let never = || lists().never(["tool_one"]);
    let cases: [ApprovalRule; 7] = [
        ApprovalRule::default(),
        ApprovalRule::Always,
        ApprovalRule::Never,
        lists().into(),
        lists().always(["tool_one"]).into(),
        never().default_needs_approval(false).into(),
        never().default_needs_approval(true).into(),
    ];
    for approval in cases {
        let text = format!("{approval:?}");
        assert!(warnings_of(approval).is_empty(), "{text}");
    }
}

#[tokio::test]
async fn test_mcp_tool_approval_names_given_as_one_string_match_exact_names_only() {
    let deny = lists()
        .always(["delete_records"])
        .default_needs_approval(false);
    assert_eq!(
        gated_of(["delete_records", "delete"], deny).await,
        ["delete_records"]
    );
    let allow = lists().never(["search_docs"]).default_needs_approval(true);
    assert_eq!(gated_of(["search_docs", "search"], allow).await, ["search"]);
}

#[tokio::test(start_paused = true)]
async fn test_tools_added_after_list_changed_use_approval_default() {
    let fake = FakeServer::new().with_tools([tool("search_docs")]);
    let approval = lists().never(["search_docs"]).default_needs_approval(true);
    let server = fake.builder().approval(approval).build().unwrap();
    assert!(gated(&tools(&server).await).is_empty());
    fake.set_tools([tool("search_docs"), tool("delete_records")]);
    fake.tell(Notice::ToolsChanged);
    settle().await;
    let list = tools(&server).await;
    assert_eq!(names(&list), ["search_docs", "delete_records"]);
    assert_eq!(gated(&list), ["delete_records"]);
}

#[tokio::test]
async fn test_prompts_use_approval_default() {
    let fake = FakeServer::new().with_prompts([prompt("summarize"), prompt("draft")]);
    let approval = lists().never(["summarize"]).default_needs_approval(true);
    let server = fake.builder().approval(approval).build().unwrap();
    assert_eq!(gated(&tools(&server).await), ["draft"]);
}

#[tokio::test]
async fn test_mcp_tool_allowed_tools() {
    let all = ["tool_one", "tool_two", "tool_three"];
    let cases: [(Option<&[&str]>, &[&str]); 5] = [
        (None, &all),
        (Some(&[]), &[]),
        (Some(&["tool_one"]), &["tool_one"]),
        (
            Some(&["tool_one", "tool_three"]),
            &["tool_one", "tool_three"],
        ),
        (Some(&["nonexistent_tool"]), &[]),
    ];
    for (allowed, expected) in cases {
        let fake = FakeServer::new().with_tools(all.map(tool));
        let mut builder = fake.builder();
        if let Some(allowed) = allowed {
            builder = builder.allowed_tools(allowed.iter().copied());
        }
        let server = builder.build().unwrap();
        assert_eq!(names(&tools(&server).await), expected);
        assert_eq!(remote(&server).await.len(), 3);
    }
}

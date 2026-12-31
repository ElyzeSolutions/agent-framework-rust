//! What the metadata of a tool says about its approval.

use agent_framework_core::Tool;
use agent_framework_core::types::Result;
use agent_framework_foundry::FoundryToolbox;
use agent_framework_mcp::{ApprovalLists, ApprovalRule, McpServer};
use serde_json::{Value, json};

use crate::support::{DOCS, docs, with_prompts};
use crate::toolboxes::{Remote, of, ruled, rules};

/// The short name of the tool in a filter.
const SHORT: &str = "microsoft_docs_search";

async fn tools(toolbox: &FoundryToolbox) -> Result<Vec<Tool>> {
    toolbox.tools(&of("ann", "1"), None).await
}

/// True when this only tool of a toolbox needs an approval.
async fn needs(remote: &Remote, tool: Value, prefix: Option<&'static str>) -> bool {
    remote.set_tools([tool]);
    let toolbox = remote.builder().server(move |server| match prefix {
        Some(prefix) => server.tool_name_prefix(prefix),
        None => server,
    });
    let tools = tools(&toolbox.build().unwrap()).await.unwrap();
    let [(_, needs)] = rules(&tools)[..] else {
        panic!("{tools:?}");
    };
    needs
}

#[tokio::test]
async fn test_discovered_tool_honors_metadata() {
    let remote = Remote::start().await;
    let guarded = format!("guarded_{DOCS}");
    for (rule, expected) in [
        (json!("always"), true),
        (json!("never"), false),
        (json!({"always": {"tool_names": [SHORT]}}), true),
        (json!({"never": {"tool_names": [SHORT]}}), false),
        (json!({"never": {"tool_names": [DOCS]}}), false),
        (json!({"never": {"tool_names": [guarded]}}), true),
        (json!({"never": {"tool_names": ["other"]}}), true),
        (json!({"always": {"tool_names": ["other"]}}), true),
        (json!({"never": {"tool_names": []}}), true),
        (json!({"never": {}}), false),
        (json!({"always": {}, "never": {}}), true),
        (
            json!({"always": {"tool_names": [SHORT]}, "never": {"tool_names": [SHORT]}}),
            true,
        ),
    ] {
        for prefix in [None, Some("guarded")] {
            let needs = needs(&remote, docs(rule.clone()), prefix).await;
            assert_eq!(needs, expected, "{rule} {prefix:?}");
        }
    }
}

/// The tool with this rule. It says about itself whether it only reads.
fn hinted(rule: Value, read_only: Option<bool>) -> Value {
    let mut tool = docs(rule);
    if let Some(read_only) = read_only {
        tool["annotations"] = json!({"readOnlyHint": read_only});
    }
    tool
}

#[tokio::test]
async fn test_remote_read_only_filter_never_grants_exemption() {
    let remote = Remote::start().await;
    for hint in [None, Some(false), Some(true)] {
        for filter in [false, true] {
            for names in [json!(null), json!([SHORT]), json!(["other"])] {
                let rule = json!({"never": {"read_only": filter, "tool_names": names}});
                assert!(needs(&remote, hinted(rule, hint), None).await);
            }
        }
    }
}

#[tokio::test]
async fn test_remote_hint_cannot_evade_overlapping_restrictive_filter() {
    let remote = Remote::start().await;
    for hint in [None, Some(false), Some(true)] {
        for filter in [false, true] {
            let always = json!({"read_only": filter});
            let rule = json!({"always": always, "never": {"tool_names": [SHORT]}});
            assert!(needs(&remote, hinted(rule, hint), None).await);
        }
    }
}

#[tokio::test]
async fn test_explicit_caller_policy_replaces_metadata() {
    let remote = Remote::start().await;
    let guarded = || format!("guarded_{DOCS}");
    let lists = ApprovalLists::new;
    // The rule of the toolbox is not even read, so a wrong one does no harm.
    for rule in [json!("always"), json!("never"), json!(null)] {
        remote.set_tools([docs(rule)]);
        for (approval, expected) in [
            (ApprovalRule::Never, false),
            (ApprovalRule::Always, true),
            (lists().always([DOCS]).into(), true),
            (
                lists()
                    .never([guarded()])
                    .default_needs_approval(true)
                    .into(),
                false,
            ),
            (lists().default_needs_approval(false).into(), false),
            (lists().into(), false),
        ] {
            let toolbox = remote.builder().approval(approval.clone());
            let toolbox = toolbox.server(|server| server.tool_name_prefix("guarded"));
            let tools = tools(&toolbox.build().unwrap()).await.unwrap();
            assert_eq!(rules(&tools), [(&*guarded(), expected)], "{approval:?}");
        }
    }
}

#[tokio::test]
async fn test_missing_approval_metadata_requires_approval() {
    let remote = Remote::start().await;
    crate::support::echo(&remote);
    for meta in [
        json!(null),
        json!({}),
        json!({"tool_configuration": {}}),
        json!({"unrelated": "always"}),
    ] {
        let mut tool = docs("never");
        tool["_meta"] = meta;
        remote.set_tools([tool]);
        let tools = tools(&with_prompts(&remote)).await.unwrap();
        assert_eq!(rules(&tools), [(DOCS, true), ("request-prompt", false)]);
    }
}

/// The list of tools fails with this text, and nothing is called.
async fn fails(tool: Value, expected: &str) {
    let remote = Remote::start().await;
    remote.set_tools([tool.clone()]);
    let toolbox = remote.toolbox();
    let error = tools(&toolbox).await.unwrap_err();
    assert!(error.message().contains(expected), "{tool}: {error}");
    assert!(error.message().contains("Foundry Toolbox"), "{error}");
    assert_eq!(remote.http.calls("tools/call").len(), 0);
}

#[tokio::test]
async fn test_malformed_approval_fails_discovery() {
    for rule in [
        json!(null),
        json!(false),
        json!(1),
        json!([]),
        json!(""),
        json!("ALWAYS"),
        json!("unknown"),
        json!({}),
        json!({"unexpected": {}}),
        json!({"never": null}),
        json!({"never": []}),
        json!({"never": {"tool_names": SHORT}}),
        json!({"never": {"tool_names": [1]}}),
        json!({"never": {"tool_names": [""]}}),
        json!({"never": {"read_only": "true"}}),
        json!({"never": {"unknown": true}}),
        json!({"always": {}, "never": {"tool_names": false}}),
    ] {
        fails(docs(rule), "approval").await;
    }
}

#[tokio::test]
async fn test_malformed_tool_configuration_fails_discovery() {
    for configuration in [json!(null), json!([]), json!("never"), json!(false)] {
        let mut tool = docs("never");
        tool["_meta"]["tool_configuration"] = configuration;
        fails(tool, "tool_configuration").await;
    }
}

#[tokio::test]
async fn test_ordinary_mcp_does_not_interpret_foundry_metadata_or_replace_custom_approval() {
    let remote = Remote::start().await;
    remote.set_tools([docs("always")]);
    let server = || McpServer::http("ordinary", remote.endpoint("weather"));
    for (approval, expected) in [(ApprovalRule::Never, false), (ApprovalRule::Always, true)] {
        let server = server().approval(approval).build().unwrap();
        for _ in 0..2 {
            let tools = server.tools(&of("ann", "1"), None).await.unwrap();
            assert_eq!(rules(&tools), [(DOCS, expected)]);
            server.reload(&of("ann", "1")).await.unwrap();
        }
    }
}

#[tokio::test]
async fn test_each_tool_uses_its_own_metadata_and_exact_server_prefix() {
    let remote = Remote::start().await;
    let named = |name: &str| json!({"never": {"tool_names": [name]}});
    remote.set_tools([
        ruled("learn___guarded", "always".into()),
        ruled("learn___safe", "never".into()),
        ruled("other___safe", named("safe")),
        ruled("learn___learn___safe", named("learn___safe")),
    ]);
    let toolbox = |is_limited: bool| {
        let toolbox = remote.builder().server(move |server| {
            let server = server.tool_name_prefix("local");
            if is_limited {
                server.allowed_tools(["learn___guarded", "learn___safe"])
            } else {
                server
            }
        });
        toolbox.build().unwrap()
    };
    let all = [
        ("local_learn___guarded", true),
        ("local_learn___safe", false),
        ("local_other___safe", true),
        ("local_learn___learn___safe", false),
    ];
    let limited = tools(&toolbox(true)).await.unwrap();
    assert_eq!(rules(&limited), all[..2]);
    assert_eq!(rules(&tools(&toolbox(false)).await.unwrap()), all);
}

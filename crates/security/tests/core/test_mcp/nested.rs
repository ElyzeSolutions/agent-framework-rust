//! A tool of the program that calls a tool of a server itself.

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolContext, ToolError};
use agent_framework_security::{LabelTracker, PRINCIPALS, PolicyEnforcer};
use serde_json::{Value, json};

use super::{Widget, may_send, tracked, trusted};
use crate::server::{ifc, ifc_for, invoke_in, label_on, result};
use crate::test_security::guard::Guard;
use crate::test_security::{
    context_label, hidden, is_reference, map, output, person, principals, text,
};

/// A tool that gives what the inner one gives. It can run it with its own context or with a new one.
fn outer(inner: &Tool, has_own_context: bool, policy: Value) -> Tool {
    let inner = inner.clone();
    let schema = json!({"type": "object"});
    let run = move |_: JsonMap, context: ToolContext| {
        let inner = inner.clone();
        let context = if has_own_context {
            context
        } else {
            ToolContext::default()
        };
        async move { invoke_in(&inner, json!({}), context).await }
    };
    let tool = Tool::with_schema("outer_tool", "", schema, run);
    tool.change(|spec| spec.additional_properties = map(policy))
}

fn for_person_a() -> Value {
    json!({
        "source_integrity": "trusted",
        "confidentiality": "user_identity",
        PRINCIPALS: person("user-a"),
    })
}

fn both() -> Value {
    json!([person("user-a")[0], person("user-b")[0]])
}

#[tokio::test]
async fn test_nested_direct_mcp_invocation_strips_unconsumed_authority_marker() {
    let wrong = json!({"ifc": {"integrity": "trusted"}});
    let cases = [
        (trusted(), wrong, "untrusted", "user_identity"),
        (
            super::believed(),
            ifc("trusted", "public"),
            "trusted",
            "private",
        ),
    ];
    for (labels, meta, integrity, confidentiality) in cases {
        for has_own_context in [false, true] {
            let widget = Widget::new(&labels, result("nested result", meta.clone())).await;
            let policy = json!({"source_integrity": "trusted", "confidentiality": "private"});
            let outer = outer(&widget.tool, has_own_context, policy);
            let tracker = Arc::new(LabelTracker::new().show_untrusted());
            let call = tracked(&tracker, &outer).await;
            let label = label_on(&output(&call)[0]);
            assert_eq!(label["integrity"], integrity);
            assert_eq!(label["confidentiality"], confidentiality);
        }
    }
}

#[tokio::test]
async fn test_nested_restriction_only_identity_ifc_preserves_server_principal() {
    for has_own_context in [false, true] {
        for hides in [false, true] {
            let labels = trusted().only_for(principals("user-a"));
            let meta = ifc_for("untrusted", person("user-b"));
            let answer = result("identity-scoped nested result", meta);
            let widget = Widget::new(&labels, answer).await;
            let outer = outer(&widget.tool, has_own_context, for_person_a());
            let guard = if hides {
                Guard::hiding(PolicyEnforcer::new())
            } else {
                super::guard()
            };
            let call = tracked(&guard.tracker, &outer).await;
            let content = &output(&call)[0];
            assert_eq!(is_reference(content), hides);
            if hides {
                let (_, label) = hidden(&guard.tracker, content);
                assert_eq!(label.metadata[PRINCIPALS], both());
            } else {
                assert_eq!(label_on(content)["metadata"][PRINCIPALS], both());
            }
            let context = context_label(&guard.tracker);
            assert_eq!(context.is_trusted(), hides);
            assert_eq!(context.metadata[PRINCIPALS], both());
            let mut sink = for_person_a();
            sink["max_allowed_confidentiality"] = "user_identity".into();
            sink["accepts_untrusted"] = true.into();
            assert!(!may_send(&guard, sink).await);
        }
    }
}

/// Python finds the outer call also when the inner one has a new context. In Rust the tool must give its context.
#[tokio::test]
async fn test_nested_mcp_parser_error_preserves_server_principal() {
    let labels = trusted().only_for(principals("user-a"));
    let meta = ifc_for("trusted", person("user-b"));
    let answer = result("identity-scoped parser detail", meta);
    let widget = Widget::built(&labels, answer, |builder| {
        builder.parse_result(|_| {
            let kind = agent_framework_core::types::ErrorKind::InvalidValue;
            Err(agent_framework_core::types::Error::new(
                kind,
                "parser failed",
            ))
        })
    })
    .await;
    let inner = widget.tool.clone();
    let schema = json!({"type": "object"});
    let outer = Tool::with_schema("outer", "", schema, move |_: JsonMap, context| {
        let inner = inner.clone();
        async move {
            let end = invoke_in(&inner, json!({}), context).await;
            assert!(matches!(end, Err(ToolError::Failed(_))));
            "caught parser failure"
        }
    });
    let outer = outer.change(|spec| spec.additional_properties = map(for_person_a()));
    let tracker = Arc::new(LabelTracker::new().show_untrusted());
    let call = tracked(&tracker, &outer).await;
    assert_eq!(text(&output(&call)[0]), "caught parser failure");
    let label = label_on(&output(&call)[0]);
    assert_eq!(label["metadata"][PRINCIPALS], both());
    assert_eq!(context_label(&tracker).metadata[PRINCIPALS], both());
}

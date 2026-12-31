//! A tool or a prompt that fails can still tell something private.

use agent_framework_core::Session;
use agent_framework_security::{Confidentiality, Integrity, Label, PRINCIPALS};
use agent_framework_testkit::reloaded;
use serde_json::json;

use super::{Widget, believed, fails, guard, may_send, public_sink, rejects, trusted};
use crate::server::{failure, ifc, result};
use crate::test_security::guard::{blocked, named, restricted, within};
use crate::test_security::{context_label, person, principals, store};

#[tokio::test]
async fn test_function_result_parser_failure_preserves_exhausted_budget_ifc_label() {
    let answer = result("private parser detail", ifc("trusted", "private"));
    let widget = Widget::without_budget(&believed(), answer).await;
    let guard = guard();
    let mut call = named(&widget.tool, json!({}), "call");
    let error = fails(&guard.before(rejects()), &mut call).await;
    assert!(error.contains("private parser detail"));
    let context = context_label(&guard.tracker);
    assert!(context.is_trusted());
    assert_eq!(context.confidentiality, Confidentiality::Private);
}

/// Python shows the text of the wrong label and makes the conversation untrusted. Here the text stays hidden, so nothing changes.
#[tokio::test]
async fn test_exhausted_aggregate_budget_enforces_ifc_on_detailed_mcp_error() {
    let wrong = json!({"ifc": {"integrity": "trusted"}});
    for (meta, is_shown) in [(ifc("trusted", "private"), true), (wrong, false)] {
        let answer = failure("private MCP error instructions", meta);
        let widget = Widget::without_budget(&believed(), answer).await;
        let guard = guard();
        let session = Session::new();
        let mut call = within(&session, named(&widget.tool, json!({}), "call"));
        let error = fails(&guard.chain(), &mut call).await;
        assert_eq!(error.contains("private MCP error"), is_shown);

        // The label is in the session, also after a restart.
        let session = reloaded(&session);
        let label = guard.tracker.scope(Some(&session)).context_label().unwrap();
        assert!(label.is_trusted());
        assert_eq!(label.is_public(), !is_shown);
        let (sink, seen) = restricted(public_sink());
        let mut call = within(&session, named(&sink, json!({}), "sink"));
        let end = guard.run(&mut call).await;
        assert_eq!(end.is_ok(), !is_shown);
        assert_eq!(seen.lock().unwrap().len(), usize::from(!is_shown));
    }
}

#[tokio::test]
async fn test_mcp_error_finalizer_updates_invocation_session_scope() {
    let answer = failure("session-private failure", ifc("trusted", "private"));
    let widget = Widget::new(&believed(), answer).await;
    let guard = guard();
    let session = Session::with_id("mcp-error-session-scope");
    let mut call = within(&session, named(&widget.tool, json!({}), "call"));
    fails(&guard.chain(), &mut call).await;
    let label = guard.tracker.scope(Some(&session)).context_label().unwrap();
    let private = Label::new(Integrity::Trusted, Confidentiality::Private);
    assert_eq!(label.without_metadata(), private);
    assert_eq!(context_label(&guard.tracker), Label::default());

    let (sink, seen) = restricted(public_sink());
    let mut call = within(&session, named(&sink, json!({}), "sink"));
    assert!(guard.run(&mut call).await.is_err());
    blocked(&call);
    assert_eq!(seen.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn test_mcp_error_without_ifc_preserves_local_identity_principals() {
    let labels = trusted().only_for(principals("user-a"));
    let answer = failure("identity-scoped failure", serde_json::Value::Null);
    let widget = Widget::new(&labels, answer).await;
    let guard = guard();
    let mut call = named(&widget.tool, json!({}), "call");
    let error = fails(&guard.chain(), &mut call).await;
    assert_eq!(error, "identity-scoped failure");
    let context = context_label(&guard.tracker);
    assert_eq!(context.principals(), Some(principals("user-a")));
    for (user, may) in [("user-a", true), ("user-b", false)] {
        let mut policy = public_sink();
        policy["max_allowed_confidentiality"] = "user_identity".into();
        policy[PRINCIPALS] = person(user);
        assert_eq!(may_send(&guard, policy).await, may);
    }
}

/// Python shows the text and makes the conversation private. Here an error never shows a hidden argument.
#[tokio::test]
async fn test_restriction_only_mcp_error_preserves_private_argument_fallback() {
    let secret = "private argument echoed by MCP error";
    let answer = failure(secret, ifc("trusted", "public"));
    let widget = Widget::new(&trusted(), answer).await;
    let guard = guard();
    let private = Label::new(Integrity::Trusted, Confidentiality::Private);
    let id = store(&guard.tracker, secret, &private);
    // The policy of the server is only for public data, so the program allows more here.
    let tool = widget.tool.clone().change(|spec| {
        let limit = ("max_allowed_confidentiality".to_owned(), "private".into());
        spec.additional_properties.extend([limit]);
    });
    let mut call = named(&tool, json!({"value": format!("[{id}]")}), "call");
    let error = fails(&guard.chain(), &mut call).await;
    assert_eq!(widget.server.count("tools/call"), 1);
    assert!(!error.contains(secret));
}

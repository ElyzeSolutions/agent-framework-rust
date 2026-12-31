//! Results for certain persons.

use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_security::{
    Confidentiality, LabelTracker, PRINCIPALS, PolicyEnforcer, Principals,
};
use agent_framework_testkit::reloaded;
use serde_json::{Value, json};

use super::{Widget, guard, may_send, projects, tracked, trusted};
use crate::server::{ifc, ifc_for, label_on, result};
use crate::test_security::guard::{Guard, blocked, named, restricted, within};
use crate::test_security::{
    context_label, is_reference, label_for, output, person, principals, run, store,
};

fn people(users: &[&str]) -> Principals {
    let people = users.iter().map(|user| person(user)[0].clone());
    Principals::read(&people.collect()).unwrap()
}

/// A destination for one person.
fn sink_of(user: &str) -> Value {
    json!({
        "source_integrity": "trusted",
        "max_allowed_confidentiality": "user_identity",
        PRINCIPALS: person(user),
    })
}

#[tokio::test]
async fn test_invalid_identity_ifc_cannot_inherit_local_principals() {
    let wrong = [
        Value::Null,
        json!([]),
        json!([{"tenant_id": "tenant-a"}]),
        json!([{"tenant_id": "", "user_id": "user-a"}]),
        json!("tenant-a/user-a"),
    ];
    for principals_of in wrong {
        let meta = if principals_of.is_null() {
            ifc("trusted", "user_identity")
        } else {
            ifc_for("trusted", principals_of)
        };
        let labels = trusted().only_for(principals("user-a"));
        let widget = Widget::new(&labels, result("identity-scoped result", meta)).await;
        let guard = Guard::hiding(PolicyEnforcer::new());
        let mut call = named(&widget.tool, json!({}), "call");
        guard.run(&mut call).await.unwrap();
        assert!(is_reference(&output(&call)[0]));
        let context = context_label(&guard.tracker);
        assert_eq!(context.confidentiality, Confidentiality::UserIdentity);
        assert!(!context.metadata.contains_key(PRINCIPALS));
        let mut sink = sink_of("user-a");
        sink["accepts_untrusted"] = true.into();
        assert!(!may_send(&guard, sink).await);
    }
}

#[tokio::test]
async fn test_restriction_only_identity_ifc_preserves_principals_across_session_restore() {
    for (is_projected, is_exhausted) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let labels = trusted().only_for(principals("user-a"));
        let meta = ifc_for("trusted", person("user-b"));
        let answer = result("identity-scoped result", meta);
        let widget = if is_exhausted {
            Widget::without_budget(&labels, answer).await
        } else {
            Widget::new(&labels, answer).await
        };
        let guard = guard();
        let session = Session::new();
        let mut call = within(&session, named(&widget.tool, json!({}), "call"));
        let chain = if is_projected {
            guard.before(projects(str::to_uppercase))
        } else {
            guard.chain()
        };
        run(&chain, &mut call).await.unwrap();
        let both = people(&["user-a", "user-b"]);
        let label = label_on(&output(&call)[0]);
        assert_eq!(label["metadata"][PRINCIPALS], both.to_value());

        // Another process goes on with the saved session.
        let session = reloaded(&session);
        let guard = super::guard();
        let context = guard.tracker.scope(Some(&session)).context_label().unwrap();
        assert_eq!(context.principals(), Some(both));
        let (sink, seen) = restricted(sink_of("user-a"));
        let mut call = within(&session, named(&sink, json!({}), "sink"));
        assert!(guard.run(&mut call).await.is_err());
        blocked(&call);
        assert_eq!(seen.lock().unwrap().len(), 0);
    }
}

#[tokio::test]
async fn test_restriction_only_identity_ifc_preserves_argument_restrictions() {
    let labels = trusted().only_for(principals("user-a"));
    let meta = ifc_for("trusted", person("user-b"));
    let widget = Widget::new(&labels, result("identity-scoped result", meta)).await;
    let tracker = Arc::new(LabelTracker::new().show_untrusted());
    let id = store(&tracker, "identity-scoped argument", &label_for("user-c"));
    let mut call = named(&widget.tool, json!({"value": format!("[{id}]")}), "call");
    run(&[Arc::clone(&tracker) as _], &mut call).await.unwrap();
    let label = label_on(&output(&call)[0]);
    let all = people(&["user-a", "user-b", "user-c"]);
    assert_eq!(label["integrity"], "trusted");
    assert_eq!(label["confidentiality"], "user_identity");
    assert_eq!(label["metadata"][PRINCIPALS], all.to_value());
    let context = context_label(&tracker);
    assert!(context.is_trusted());
    assert_eq!(context.principals(), Some(all));
}

#[tokio::test]
async fn test_copied_mcp_tool_uses_copy_as_result_authority_owner() {
    let labels = trusted().only_for(principals("user-a"));
    let meta = ifc_for("trusted", person("user-b"));
    let widget = Widget::new(&labels, result("copied tool result", meta)).await;
    let copy = widget.tool.clone();
    let copy = copy.change(|spec| spec.name = "copy".into());
    let call = tracked(&guard().tracker, &copy).await;
    let label = label_on(&output(&call)[0]);
    let both = people(&["user-a", "user-b"]);
    assert_eq!(label["metadata"][PRINCIPALS], both.to_value());
}

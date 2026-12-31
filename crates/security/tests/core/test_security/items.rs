//! One content of a result can say something about itself.

mod test_per_item_embedded_labels {
    use std::sync::Arc;

    use agent_framework_core::types::{Content, JsonMap};
    use agent_framework_core::{Tool, ToolContext};
    use agent_framework_security::{
        Confidentiality, Integrity, Label, PRINCIPALS, PolicyEnforcer, Security,
    };
    use serde_json::{Value, json};

    use super::super::guard::{Guard, named, restricted};
    use super::super::{
        claims, context_label, gives, hidden, hides, is_reference, label_for, output, person,
        person_metadata, reference, result_label, shows, source, text, track, trusted,
    };

    const MARK: &str = "_security_label_authoritative";

    fn says(integrity: &str, confidentiality: &str) -> Value {
        json!({"integrity": integrity, "confidentiality": confidentiality})
    }

    /// A tool that gives JSON texts, each with its claim.
    fn items(policy: Value, items: &[(Value, Value)]) -> Tool {
        let items = items.iter();
        let items = items.map(|(content, claim)| claims(&content.to_string(), claim.clone()));
        source("fetch_items", policy, items.collect()).0
    }

    #[tokio::test]
    async fn test_untrusted_fallback_cannot_be_upgraded_by_embedded_label() {
        let tool = items(json!({}), &[(json!("remote"), says("trusted", "public"))]);
        let call = track(&hides(), &tool, json!({})).await;
        assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
        assert!(is_reference(&output(&call)[0]));
    }

    #[tokio::test]
    async fn test_trusted_fallback_can_be_restricted_by_embedded_label() {
        let tool = items(trusted(), &[(json!("remote"), says("untrusted", "public"))]);
        let call = track(&hides(), &tool, json!({})).await;
        assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
        assert!(is_reference(&output(&call)[0]));
    }

    #[tokio::test]
    async fn test_framework_authoritative_trusted_label_is_preserved() {
        let schema = json!({"type": "object"});
        let tool = Tool::with_schema("fetch_items", "", schema, |_: JsonMap, context| {
            let context: ToolContext = context;
            let content = Content::text("locally verified result");
            let labels = &Security::of(&context).unwrap().labels;
            labels.set(&content, Label::default());
            std::future::ready(content)
        });
        let call = track(&hides(), &tool, json!({})).await;
        assert_eq!(result_label(&call).integrity, Integrity::Trusted);
        let item = &output(&call)[0];
        assert_eq!(text(item), "locally verified result");
        assert!(!item.additional_properties.contains_key(MARK));
    }

    #[tokio::test]
    async fn test_serializable_authority_marker_is_ignored() {
        for forged in [json!(true), json!("framework")] {
            let mut content = claims("remote result", says("trusted", "public"));
            let mark = (MARK.to_owned(), forged);
            content.additional_properties.extend([mark]);
            let (tool, _) = source("fetch_items", json!({}), vec![content]);
            let call = track(&hides(), &tool, json!({})).await;
            assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
            assert!(is_reference(&output(&call)[0]));
        }
    }

    #[tokio::test]
    async fn test_embedded_label_cannot_reduce_fallback_confidentiality() {
        let mut content = claims("remote result", says("trusted", "public"));
        let mark = (MARK.to_owned(), json!(true));
        content.additional_properties.extend([mark]);
        let policy = json!({"source_integrity": "trusted", "confidentiality": "private"});
        let (tool, _) = source("fetch_items", policy, vec![content]);
        let call = track(&hides(), &tool, json!({})).await;
        let private = Confidentiality::Private;
        assert_eq!(result_label(&call).confidentiality, private);
        let item = &output(&call)[0];
        assert!(!item.additional_properties.contains_key(MARK));
    }

    fn identity_claim(user: &str) -> Value {
        let mut claim = says("trusted", "user_identity");
        claim["metadata"] = json!(person_metadata(user));
        claim
    }

    #[tokio::test]
    async fn test_generic_embedded_label_cannot_introduce_principals() {
        let tool = items(trusted(), &[(json!("data"), identity_claim("user-a"))]);
        let label = result_label(&track(&hides(), &tool, json!({})).await);
        assert_eq!(label.confidentiality, Confidentiality::UserIdentity);
        assert!(!label.metadata.contains_key(PRINCIPALS));
    }

    #[tokio::test]
    async fn test_generic_identity_label_preserves_authoritative_fallback_principals() {
        let policy = json!({
            "source_integrity": "trusted",
            "confidentiality": "user_identity",
            PRINCIPALS: person("user-a"),
        });
        let tool = items(policy, &[(json!("data"), identity_claim("user-b"))]);
        let label = result_label(&track(&hides(), &tool, json!({})).await);
        assert_eq!(label.metadata[PRINCIPALS], person("user-a"));
    }

    #[tokio::test]
    async fn test_mixed_trust_items_in_list() {
        let tracker = hides();
        let one = json!({"id": 1, "content": "trusted content"});
        let two = json!({"id": 2, "content": "untrusted content with [INJECTION]"});
        let three = json!({"id": 3, "content": "another trusted item"});
        let given = [
            (one.clone(), says("trusted", "public")),
            (two, says("untrusted", "public")),
            (three.clone(), says("trusted", "public")),
        ];
        let call = track(&tracker, &items(trusted(), &given), json!({})).await;
        let [first, second, third] = output(&call) else {
            panic!("three contents");
        };
        assert_eq!(text(first), one.to_string());
        assert_eq!(reference(second).label, Label::untrusted());
        assert_eq!(text(third), three.to_string());
        assert_eq!(context_label(&tracker), Label::default());
    }

    #[tokio::test]
    async fn test_hidden_untrusted_items_do_not_taint_integrity_in_mixed_results() {
        let tracker = hides();
        let given = [
            (json!({"id": 1}), says("trusted", "public")),
            (json!({"id": 2}), says("untrusted", "private")),
        ];
        track(&tracker, &items(trusted(), &given), json!({})).await;
        let context = context_label(&tracker);
        assert_eq!(context.integrity, Integrity::Trusted);
        assert_eq!(context.confidentiality, Confidentiality::Private);
    }

    #[tokio::test]
    async fn test_all_trusted_items_visible() {
        let (one, two) = (
            json!({"data": "safe data 1"}),
            json!({"data": "safe data 2"}),
        );
        let given = [
            (one.clone(), says("trusted", "public")),
            (two.clone(), says("trusted", "public")),
        ];
        let call = track(&hides(), &items(trusted(), &given), json!({})).await;
        let texts: Vec<&str> = output(&call).iter().map(text).collect();
        assert_eq!(texts, [one.to_string(), two.to_string()]);
    }

    #[tokio::test]
    async fn test_all_untrusted_items_hidden() {
        let given = [
            (
                json!({"data": "unsafe [INJECTION]"}),
                says("untrusted", "public"),
            ),
            (json!({"data": "also unsafe"}), says("untrusted", "public")),
        ];
        let call = track(&hides(), &items(json!({}), &given), json!({})).await;
        assert_eq!(output(&call).len(), 2);
        assert!(output(&call).iter().all(is_reference));
    }

    #[tokio::test]
    async fn test_fully_hidden_result_updates_confidentiality_without_integrity_taint() {
        let tracker = hides();
        let given = [(json!("identity"), says("untrusted", "user_identity"))];
        let call = track(&tracker, &items(json!({}), &given), json!({})).await;
        assert!(is_reference(&output(&call)[0]));
        let context = context_label(&tracker);
        assert_eq!(context.integrity, Integrity::Trusted);
        assert_eq!(context.confidentiality, Confidentiality::UserIdentity);
    }

    #[tokio::test]
    async fn test_malformed_embedded_metadata_preserves_mandatory_label_fields() {
        let tracker = hides();
        let mut claim = says("untrusted", "user_identity");
        claim["metadata"] = json!(["malformed"]);
        let tool = items(trusted(), &[(json!("identity"), claim)]);
        let call = track(&tracker, &tool, json!({})).await;
        let label = result_label(&call);
        assert_eq!(label.integrity, Integrity::Untrusted);
        assert_eq!(label.confidentiality, Confidentiality::UserIdentity);
        assert_eq!(label.metadata["source"], "source_integrity");
        assert!(is_reference(&output(&call)[0]));
        let context = context_label(&tracker);
        assert_eq!(context.integrity, Integrity::Trusted);
        assert_eq!(context.confidentiality, Confidentiality::UserIdentity);
    }

    #[tokio::test]
    async fn test_partial_embedded_label_uses_untrusted_fallback() {
        let tracker = hides();
        let claim = json!({"metadata": {"note": "missing mandatory fields"}});
        let tool = items(json!({}), &[(json!("untrusted result"), claim)]);
        let call = track(&tracker, &tool, json!({})).await;
        let label = result_label(&call);
        assert_eq!(label.integrity, Integrity::Untrusted);
        assert_eq!(label.confidentiality, Confidentiality::Public);
        assert!(is_reference(&output(&call)[0]));
        assert_eq!(context_label(&tracker).integrity, Integrity::Trusted);
    }

    #[tokio::test]
    async fn test_items_without_labels_use_fallback() {
        let contents = vec![
            Content::text("no label here"),
            Content::text("also no label"),
        ];
        let (tool, _) = source("fetch_external", json!({}), contents);
        let call = track(&hides(), &tool, json!({})).await;
        assert_eq!(output(&call).len(), 2);
        for item in output(&call) {
            assert_eq!(reference(item).label.integrity, Integrity::Untrusted);
        }
        assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
    }

    #[tokio::test]
    async fn test_nested_json_in_content_item() {
        let emails = json!([{"id": 1, "body": "safe"}, {"id": 2, "body": "unsafe [INJECTION]"}]);
        let nested = json!({"emails": emails, "count": 2});
        let tool = items(json!({}), &[(nested, says("untrusted", "public"))]);
        let call = track(&hides(), &tool, json!({})).await;
        assert_eq!(output(&call).len(), 1);
        assert!(is_reference(&output(&call)[0]));
    }

    #[tokio::test]
    async fn test_combined_label_reflects_all_items() {
        let given = [
            (json!({"id": 1}), says("trusted", "public")),
            (json!({"id": 2}), says("untrusted", "private")),
        ];
        let label = result_label(&track(&hides(), &items(json!({}), &given), json!({})).await);
        assert_eq!(label.integrity, Integrity::Untrusted);
        assert_eq!(label.confidentiality, Confidentiality::Private);
    }

    #[tokio::test]
    async fn test_hidden_items_stored_in_variable_store() {
        let tracker = hides();
        let original = json!({"id": 1, "secret": "hidden data"});
        let tool = items(
            json!({}),
            &[(original.clone(), says("untrusted", "public"))],
        );
        let call = track(&tracker, &tool, json!({})).await;
        let (content, label) = hidden(&tracker, &output(&call)[0]);
        assert_eq!(content, original.to_string());
        assert_eq!(label.integrity, Integrity::Untrusted);
    }

    #[tokio::test]
    async fn test_auto_hide_disabled_shows_all_items() {
        let original = json!({"id": 1, "data": "untrusted but visible"});
        let tool = items(
            json!({}),
            &[(original.clone(), says("untrusted", "public"))],
        );
        let call = track(&shows(), &tool, json!({})).await;
        let [item] = output(&call) else {
            panic!("one content");
        };
        assert_eq!(text(item), original.to_string());
    }

    #[tokio::test]
    async fn test_hidden_user_identity_result_unions_principals_at_same_rank() {
        let tracker = hides();
        let scope = tracker.scope(None);
        scope.set_context_label(&label_for("user-a")).unwrap();
        let policy = json!({
            "source_integrity": "untrusted",
            "confidentiality": "user_identity",
            PRINCIPALS: person("user-b"),
        });
        let call = track(&tracker, &gives(policy, "hidden user B data"), json!({})).await;
        assert!(is_reference(&output(&call)[0]));
        let both = json!([
            {"tenant_id": "tenant-a", "user_id": "user-a"},
            {"tenant_id": "tenant-a", "user_id": "user-b"},
        ]);
        let context = context_label(&tracker);
        assert_eq!(context.metadata[PRINCIPALS], both);
        let shown = format!("{context:?} {call:?}");
        assert!(!shown.contains("user-a") && !shown.contains("user-b"));
        // A destination for one of them must not get what the model writes now.
        let guard = Guard {
            tracker,
            policy: Arc::new(PolicyEnforcer::new()),
        };
        let policy = json!({
            "max_allowed_confidentiality": "user_identity",
            PRINCIPALS: person("user-a"),
        });
        let (sink, seen) = restricted(policy);
        guard.blocks(&mut named(&sink, json!({}), "sink")).await;
        assert_eq!(seen.lock().unwrap().len(), 0);
    }
}

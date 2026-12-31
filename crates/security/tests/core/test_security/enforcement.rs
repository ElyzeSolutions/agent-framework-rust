//! The policy blocks a call against the rules.

mod test_policy_enforcement_middleware {
    use agent_framework_core::types::Content;
    use agent_framework_security::{Label, PolicyEnforcer};
    use serde_json::json;

    use super::super::guard::{Guard, named, plain, restricted};
    use super::super::{Seen, output, source, text};

    fn blocks() -> Guard {
        Guard::new(PolicyEnforcer::new().allow_untrusted(["allowed_function"]))
    }

    fn count(seen: &Seen) -> usize {
        seen.lock().unwrap().len()
    }

    #[tokio::test]
    async fn test_trusted_call_allowed() {
        let (tool, seen) = restricted(json!({}));
        let mut call = named(&tool, plain(), "call");
        blocks().run(&mut call).await.unwrap();
        assert_eq!(text(&output(&call)[0]), "result");
        assert_eq!(count(&seen), 1);
    }

    #[tokio::test]
    async fn test_invalid_tool_policy_is_blocked() {
        let policies = [
            json!({"source_integrity": "TRUSTED"}),
            json!({"source_integrity": null}),
            json!({"confidentiality": "PUBLIC"}),
            json!({"confidentiality": null}),
            json!({"max_allowed_confidentiality": "PUBLIC"}),
            json!({"max_allowed_confidentiality": null}),
            json!({"accepts_untrusted": "true"}),
            json!({"accepts_untrusted": null}),
            json!({"max_allowed_confidentialty": "public"}),
            json!({"Max_Allowed_Confidentiality": "public"}),
        ];
        for policy in policies {
            // Also a policy that only warns blocks this one.
            let guard = Guard::new(PolicyEnforcer::new().only_warn());
            let (tool, seen) = restricted(policy);
            let answer = guard.blocks(&mut named(&tool, plain(), "call")).await;
            assert_eq!(count(&seen), 0);
            assert_eq!(answer["violation_type"], "invalid_policy");
            assert_eq!(guard.last_violation()["type"], "invalid_policy");
        }
    }

    #[tokio::test]
    async fn test_unrelated_tool_metadata_is_allowed() {
        let note = "integration-owned metadata";
        let policy = json!({"confidentiality_note": note, "provider_feature": true});
        let (tool, seen) = restricted(policy);
        let guard = Guard::new(PolicyEnforcer::new());
        guard.run(&mut named(&tool, plain(), "call")).await.unwrap();
        assert_eq!(count(&seen), 1);
    }

    #[tokio::test]
    async fn test_untrusted_call_blocked() {
        let guard = blocks();
        guard.context(&Label::untrusted());
        let (tool, seen) = restricted(json!({}));
        let answer = guard.blocks(&mut named(&tool, plain(), "call")).await;
        let error = answer["error"].as_str().unwrap();
        assert!(error.contains("Policy violation"));
        assert_eq!(count(&seen), 0);
    }

    #[tokio::test]
    async fn test_untrusted_call_allowed_for_whitelisted_tool() {
        let guard = blocks();
        guard.context(&Label::untrusted());
        let result = vec![Content::text("allowed result")];
        let (tool, _) = source("allowed_function", json!({}), result);
        let mut call = named(&tool, plain(), "call");
        guard.run(&mut call).await.unwrap();
        assert_eq!(text(&output(&call)[0]), "allowed result");
    }

    #[test]
    fn test_audit_log_recording() {
        assert_eq!(blocks().scope().audit_log().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn test_legacy_user_identity_violation_with_approval_does_not_execute_tool() {
        let guard = Guard::hiding(PolicyEnforcer::new().ask_person());
        let policy = json!({"source_integrity": "trusted", "confidentiality": "user_identity"});
        let (reads, _) = source("reads_user_identity", policy, vec![Content::text("secret")]);
        guard
            .run(&mut named(&reads, json!({}), "read"))
            .await
            .unwrap();
        let (tool, seen) = restricted(json!({"max_allowed_confidentiality": "private"}));
        let answer = guard
            .blocks(&mut named(&tool, json!({"value": "x"}), "send"))
            .await;
        assert_eq!(answer["violation_type"], "unsafe_approval_binding");
        assert_eq!(count(&seen), 0);
    }
}

mod test_policy_enforcement_with_context_label {
    use agent_framework_core::types::Content;
    use agent_framework_security::{Label, PolicyEnforcer};
    use serde_json::json;

    use super::super::guard::{Guard, named, restricted};
    use super::super::{output, source, text};

    fn untrusted_guard() -> Guard {
        let guard = Guard::new(PolicyEnforcer::new().allow_untrusted(["allowed_function"]));
        guard.scope().restrict(&Label::untrusted()).unwrap();
        guard
    }

    #[tokio::test]
    async fn test_policy_blocks_in_untrusted_context() {
        let (tool, seen) = restricted(json!({}));
        let answer = untrusted_guard()
            .blocks(&mut named(&tool, json!({}), "one"))
            .await;
        assert!(
            answer["error"]
                .as_str()
                .unwrap()
                .contains("untrusted context")
        );
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_policy_allows_whitelisted_tool_in_untrusted_context() {
        let (tool, _) = source(
            "allowed_function",
            json!({}),
            vec![Content::text("allowed")],
        );
        let mut call = named(&tool, json!({}), "one");
        untrusted_guard().run(&mut call).await.unwrap();
        assert_eq!(text(&output(&call)[0]), "allowed");
    }
}

mod test_max_allowed_confidentiality {
    use agent_framework_core::types::JsonMap;
    use agent_framework_security::{
        Confidentiality, Integrity, Label, PRINCIPALS, PolicyEnforcer, combine,
    };
    use serde_json::{Value, json};

    use super::super::guard::{Guard, named, restricted};
    use super::super::{label_for, person, person_metadata};

    /// Runs a tool in a conversation. `None`: it ran.
    async fn send(label: &Label, policy: Value) -> Option<Value> {
        let guard = Guard::new(PolicyEnforcer::new());
        guard.scope().restrict(label).unwrap();
        let (tool, seen) = restricted(policy);
        let mut call = named(&tool, json!({}), "one");
        if guard.run(&mut call).await.is_ok() {
            assert_eq!(seen.lock().unwrap().len(), 1);
            return None;
        }
        assert!(seen.lock().unwrap().is_empty());
        Some(super::super::guard::blocked(&call))
    }

    fn at(confidentiality: Confidentiality) -> Label {
        Label::new(Integrity::Trusted, confidentiality)
    }

    fn limit(limit: &str) -> Value {
        json!({"max_allowed_confidentiality": limit})
    }

    #[tokio::test]
    async fn test_public_data_allowed_to_public_destination() {
        let answer = send(&at(Confidentiality::Public), limit("public")).await;
        assert!(answer.is_none());
    }

    #[tokio::test]
    async fn test_private_data_blocked_from_public_destination() {
        let answer = send(&at(Confidentiality::Private), limit("public")).await;
        let answer = answer.unwrap();
        assert!(answer["error"].as_str().unwrap().contains("exfiltration"));
    }

    #[tokio::test]
    async fn test_user_identity_data_blocked_from_private_destination() {
        let answer = send(&at(Confidentiality::UserIdentity), limit("private")).await;
        assert!(answer.is_some());
    }

    #[tokio::test]
    async fn test_private_data_allowed_to_private_destination() {
        let answer = send(&at(Confidentiality::Private), limit("private")).await;
        assert!(answer.is_none());
    }

    #[tokio::test]
    async fn test_combined_integrity_and_confidentiality_violation() {
        let label = Label::new(Integrity::Untrusted, Confidentiality::Private);
        let mut policy = limit("public");
        policy["accepts_untrusted"] = false.into();
        let answer = send(&label, policy).await.unwrap();
        let both = json!(["untrusted_context", "max_allowed_confidentiality"]);
        assert_eq!(answer["violations"], both);
    }

    fn destination(principals: Option<Value>) -> Value {
        let mut policy = limit("user_identity");
        if let Some(principals) = principals {
            policy[PRINCIPALS] = principals;
        }
        policy
    }

    #[tokio::test]
    async fn test_matching_user_identity_principal_is_allowed() {
        let policy = destination(Some(person("user-a")));
        assert!(send(&label_for("user-a"), policy).await.is_none());
    }

    #[tokio::test]
    async fn test_user_identity_principal_mismatch_is_blocked() {
        let own = || person_metadata("user-a");
        let other_tenant = json!([{"tenant_id": "tenant-b", "user_id": "user-a"}]);
        let malformed = json!({"tenant_id": "tenant-a", "user_id": "user-a"});
        let mut malformed_source = own();
        malformed_source.insert(PRINCIPALS.to_owned(), malformed.clone());
        let cases = [
            (own(), Some(person("user-b"))),
            (own(), Some(other_tenant)),
            (JsonMap::new(), Some(person("user-a"))),
            (own(), None),
            (malformed_source, Some(person("user-a"))),
            (own(), Some(malformed)),
        ];
        for (metadata, principals) in cases {
            let label = at(Confidentiality::UserIdentity).with_metadata(metadata);
            let answer = send(&label, destination(principals)).await.unwrap();
            assert_eq!(answer["violation_type"], "principal_mismatch");
        }
    }

    #[tokio::test]
    async fn test_combined_principals_require_destination_subset() {
        let label = combine([&label_for("user-a"), &label_for("user-b")]);
        let policy = destination(Some(person("user-a")));
        assert!(send(&label, policy).await.is_some());
    }
}

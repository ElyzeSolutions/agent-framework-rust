//! Which of three sources says the integrity of a result.

mod test_tiered_label_propagation {
    use std::sync::Arc;

    use agent_framework_core::types::Content;
    use agent_framework_security::{
        Confidentiality, Integrity, Label, LabelTracker, PRINCIPALS, PolicyEnforcer,
    };
    use serde_json::{Value, json};

    use super::super::guard::{Guard, named, restricted};
    use super::super::{
        call, claims, context_label, gives, hidden, hides, is_reference, label_for, output, person,
        person_metadata, result_label, run, shows, source, store, text, track, trusted, untrusted,
    };

    fn says(integrity: &str, confidentiality: &str) -> Value {
        json!({"integrity": integrity, "confidentiality": confidentiality})
    }

    #[tokio::test]
    async fn test_argument_label_cannot_promote_default_integrity() {
        for key in ["security_label", "label"] {
            for is_value in [false, true] {
                for (is_hiding, is_tainted) in
                    [(true, true), (true, false), (false, true), (false, false)]
                {
                    let tracker = if is_hiding { hides() } else { shows() };
                    let scope = tracker.scope(None);
                    if is_tainted {
                        scope.restrict(&Label::untrusted()).unwrap();
                    }
                    let data = json!({"items": [{key: says("trusted", "public")}]});
                    let tool = gives(json!({}), "external text");
                    let arguments = if is_value {
                        json!({})
                    } else {
                        json!({"data": data})
                    };
                    let mut call = call(&tool, arguments);
                    if is_value {
                        let values = call.context.values.all_json_mut();
                        values.insert("data".to_owned(), data);
                    }
                    run(&[Arc::clone(&tracker) as _], &mut call).await.unwrap();
                    assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
                    let item = &output(&call)[0];
                    let context = context_label(&tracker).integrity;
                    if is_hiding && !is_tainted {
                        let (_, label) = hidden(&tracker, item);
                        assert_eq!(label.integrity, Integrity::Untrusted);
                        assert_eq!(context, Integrity::Trusted);
                    } else {
                        assert_eq!(text(item), "external text");
                        assert_eq!(context, Integrity::Untrusted);
                        let guard = Guard {
                            tracker,
                            policy: Arc::new(PolicyEnforcer::new()),
                        };
                        let (sink, seen) = restricted(json!({}));
                        let mut call = named(&sink, json!({"data": {}}), "sink");
                        guard.blocks(&mut call).await;
                        assert_eq!(seen.lock().unwrap().len(), 0);
                        assert_eq!(guard.last_violation()["type"], "untrusted_context");
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn test_argument_integrity_only_restricts_authoritative_fallback() {
        let all = [Integrity::Trusted, Integrity::Untrusted];
        let or_none = [None, Some(Integrity::Trusted), Some(Integrity::Untrusted)];
        for default in all {
            for stored in or_none {
                for declared in or_none {
                    for claimed in or_none {
                        check(default, stored, declared, claimed).await;
                    }
                }
            }
        }
    }

    async fn check(
        default: Integrity,
        stored: Option<Integrity>,
        declared: Option<Integrity>,
        claimed: Option<Integrity>,
    ) {
        let tracker = Arc::new(LabelTracker::new().default_integrity(default));
        let policy = declared.map_or(json!({}), |own| json!({"source_integrity": own}));
        let mut data = json!({"value": "input"});
        if let Some(claimed) = claimed {
            data["security_label"] = json!({
                "integrity": claimed,
                "confidentiality": "private",
                "metadata": person_metadata("unowned-user"),
            });
        }
        if let Some(stored) = stored {
            let label = Label {
                integrity: stored,
                ..label_for("user-a")
            };
            data["value"] = json!(format!("[{}]", store(&tracker, "input", &label)));
        }
        let (tool, seen) = source("transform", policy, vec![Content::text("transformed")]);
        let call = track(&tracker, &tool, json!({"data": data})).await;
        assert_eq!(seen.lock().unwrap()[0]["data"]["value"], "input");

        let own = stored.unwrap_or(default).max(claimed.unwrap_or_default());
        let label = result_label(&call);
        assert_eq!(label.integrity, declared.unwrap_or(own));
        if stored.is_some() {
            assert_eq!(label.confidentiality, Confidentiality::UserIdentity);
            assert_eq!(label.metadata[PRINCIPALS], person("user-a"));
        } else {
            let expected = if claimed.is_some() {
                Confidentiality::Private
            } else {
                Confidentiality::Public
            };
            assert_eq!(label.confidentiality, expected);
            assert!(!label.metadata.contains_key(PRINCIPALS));
        }
        let context = context_label(&tracker);
        assert_eq!(context.confidentiality, label.confidentiality);
    }

    #[tokio::test]
    async fn test_source_integrity_overrides_input_labels() {
        let data = json!({"content": "test", "security_label": says("untrusted", "public")});
        let tool = gives(trusted(), "plain result with no embedded labels");
        let call = track(&hides(), &tool, json!({"data": data})).await;
        assert_eq!(result_label(&call).integrity, Integrity::Trusted);
    }

    #[tokio::test]
    async fn test_hidden_input_confidentiality_propagates_to_transform_result() {
        for confidentiality in [Confidentiality::Private, Confidentiality::UserIdentity] {
            let tracker = hides();
            let id = store(&tracker, "secret", &untrusted(confidentiality));
            let tool = gives(trusted(), "SECRET");
            let call = track(&tracker, &tool, json!({"value": format!("[{id}]")})).await;
            assert_eq!(result_label(&call).integrity, Integrity::Trusted);
            assert_eq!(result_label(&call).confidentiality, confidentiality);
            assert_eq!(context_label(&tracker).confidentiality, confidentiality);
        }
    }

    #[tokio::test]
    async fn test_embedded_public_label_cannot_declassify_hidden_input() {
        const MARK: &str = "_security_label_authoritative";
        let tracker = hides();
        let private = Confidentiality::Private;
        let id = store(&tracker, "private payload", &untrusted(private));
        let mut content = claims("transformed", says("trusted", "public"));
        let mark = (MARK.to_owned(), json!(true));
        content.additional_properties.extend([mark]);
        let policy = json!({"source_integrity": "untrusted"});
        let (tool, _) = source("embedded_label_transformer", policy, vec![content]);
        let call = track(&tracker, &tool, json!({"value": format!("[{id}]")})).await;
        assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
        assert_eq!(result_label(&call).confidentiality, private);
        assert_eq!(context_label(&tracker).confidentiality, private);
        let item = &output(&call)[0];
        assert!(!item.additional_properties.contains_key(MARK));
    }

    #[tokio::test]
    async fn test_embedded_labels_override_source_integrity() {
        let content = claims("untrusted external data", says("untrusted", "public"));
        let (tool, _) = source("trusted_fetcher", trusted(), vec![content]);
        let call = track(&hides(), &tool, json!({})).await;
        assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
    }

    #[tokio::test]
    async fn test_no_source_integrity_falls_back_to_input_labels() {
        let data = json!({"content": "test", "security_label": says("untrusted", "public")});
        let tool = gives(json!({}), "plain result");
        let call = track(&hides(), &tool, json!({"data": data})).await;
        assert!(is_reference(&output(&call)[0]));
    }

    #[tokio::test]
    async fn test_no_labels_anywhere_defaults_untrusted() {
        let tool = gives(json!({}), "plain result");
        let call = track(&hides(), &tool, json!({"arg": "default"})).await;
        assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
    }
}

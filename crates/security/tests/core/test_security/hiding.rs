//! Untrusted results do not reach the model.

mod test_automatic_hiding {
    use std::sync::Arc;

    use agent_framework_core::types::JsonMap;
    use agent_framework_core::{Tool, ToolCall, ToolContext};
    use agent_framework_security::{Confidentiality, Integrity, LabelTracker, Security};
    use serde_json::{Value, json};

    use super::super::{
        context_label, gives, hidden, hides, is_reference, label_for, output, person, reference,
        result_label, shows, store, text, track, trusted, untrusted,
    };

    #[tokio::test]
    async fn test_untrusted_result_auto_hidden() {
        let tracker = hides();
        let call = track(&tracker, &gives(json!({}), "sensitive data"), json!({})).await;
        let [item] = output(&call) else {
            panic!("one content");
        };
        assert!(reference(item).variable_id.starts_with("var_"));
        assert_eq!(hidden(&tracker, item).0, "sensitive data");
        assert!(!text(item).contains("sensitive data"));
    }

    #[tokio::test]
    async fn test_trusted_result_not_hidden() {
        let call = track(&hides(), &gives(trusted(), "trusted data"), json!({})).await;
        let [item] = output(&call) else {
            panic!("one content");
        };
        assert_eq!(text(item), "trusted data");
        assert!(!is_reference(item));
    }

    #[tokio::test]
    async fn test_auto_hide_disabled() {
        let call = track(&shows(), &gives(json!({}), "sensitive data"), json!({})).await;
        let [item] = output(&call) else {
            panic!("one content");
        };
        assert_eq!(text(item), "sensitive data");
        assert!(!is_reference(item));
    }

    #[tokio::test]
    async fn test_variable_metadata_tracking() {
        let tracker = hides();
        let call = track(&tracker, &gives(json!({}), "private data"), json!({})).await;
        let id = reference(&output(&call)[0]).variable_id;
        let metadata = tracker.scope(None).variables().metadata(&id).unwrap();
        assert_eq!(metadata.unwrap()["function_name"], "test_function");
    }

    #[tokio::test]
    async fn test_list_variables() {
        let tracker = hides();
        let mut expected = Vec::new();
        for data in ["data1", "data2"] {
            let call = track(&tracker, &gives(json!({}), data), json!({})).await;
            expected.push(reference(&output(&call)[0]).variable_id);
        }
        let mut ids = tracker.scope(None).variables().ids().unwrap();
        ids.sort();
        expected.sort();
        assert_eq!(ids, expected);
    }

    /// A tool finds the state in its context, and nowhere else.
    #[tokio::test]
    async fn test_thread_local_middleware_access() {
        let tracker = hides();
        let scope = tracker.scope(None);
        let schema = json!({"type": "object"});
        let tool = Tool::with_schema("look", "", schema, move |_: JsonMap, context| {
            let context: ToolContext = context;
            let own = Security::of(&context).map(|security| security.scope == scope);
            std::future::ready(format!("{own:?}"))
        });
        let tool = tool.with_property("source_integrity", "trusted");
        let call = track(&tracker, &tool, json!({})).await;
        assert_eq!(text(&output(&call)[0]), "Some(true)");
    }

    #[tokio::test]
    async fn test_inspect_variable_uses_middleware_store() {
        let tracker = hides();
        let call = track(&tracker, &gives(json!({}), "hidden content"), json!({})).await;
        let (content, label) = hidden(&tracker, &output(&call)[0]);
        assert_eq!(content, "hidden content");
        assert_eq!(label.integrity, Integrity::Untrusted);
    }

    /// Asks for a hidden content. The answer is the call and the JSON that the model sees.
    async fn inspect(tracker: &Arc<LabelTracker>, arguments: Value) -> (ToolCall, Value) {
        let mut tools = tracker.security_tools().into_iter();
        let tool = tools
            .find(|tool| tool.name() == "inspect_variable")
            .unwrap();
        let call = track(tracker, &tool, arguments).await;
        let [item] = output(&call) else {
            panic!("one content");
        };
        assert!(!is_reference(item));
        let shown = serde_json::from_str(text(item)).unwrap();
        (call, shown)
    }

    #[tokio::test]
    async fn test_inspect_variable_bypasses_auto_hide_and_taints_context() {
        let tracker = hides();
        let label = untrusted(Confidentiality::Private);
        let id = store(&tracker, "raw untrusted payload", &label);
        assert_eq!(context_label(&tracker).integrity, Integrity::Trusted);
        let arguments = json!({"variable_id": id, "reason": "validate exposure behavior"});
        let (_, shown) = inspect(&tracker, arguments).await;
        assert_eq!(shown["inspected"], true);
        assert_eq!(shown["variable_id"], json!(id));
        assert_eq!(shown["content"], "raw untrusted payload");
        assert_eq!(context_label(&tracker).integrity, Integrity::Untrusted);
    }

    #[tokio::test]
    async fn test_inspect_variable_id_not_expanded() {
        let tracker = shows();
        let label = untrusted(Confidentiality::Private);
        let id = store(&tracker, "raw untrusted payload", &label);
        let arguments = json!({"variable_id": id, "reason": "no expansion"});
        let (call, shown) = inspect(&tracker, arguments).await;
        assert_eq!(call.arguments["variable_id"], json!(id));
        assert_eq!(shown["inspected"], true);
        assert_eq!(shown["content"], "raw untrusted payload");
    }

    #[tokio::test]
    async fn test_inspect_variable_propagates_user_identity() {
        let tracker = shows();
        let mut label = label_for("user-123");
        label.integrity = Integrity::Untrusted;
        let id = store(&tracker, "secret", &label);
        let arguments = json!({"variable_id": id, "reason": "propagate user identity"});
        let (call, _) = inspect(&tracker, arguments).await;
        for label in [result_label(&call), context_label(&tracker)] {
            assert_eq!(label.integrity, Integrity::Untrusted);
            assert_eq!(label.confidentiality, Confidentiality::UserIdentity);
            let persons = label.principals().unwrap().to_value();
            assert_eq!(persons, person("user-123"));
        }
    }

    #[tokio::test]
    async fn test_inspect_variable_propagates_private() {
        let tracker = shows();
        let id = store(&tracker, "secret", &untrusted(Confidentiality::Private));
        let arguments = json!({"variable_id": id, "reason": "propagate private"});
        let (call, _) = inspect(&tracker, arguments).await;
        let private = Confidentiality::Private;
        assert_eq!(result_label(&call).confidentiality, private);
        assert_eq!(context_label(&tracker).confidentiality, private);
    }

    async fn check_error(tracker: &Arc<LabelTracker>, arguments: Value, expected: Integrity) {
        let (call, shown) = inspect(tracker, arguments).await;
        assert_eq!(shown["security_label"], Value::Null);
        assert!(shown.get("error").is_some());
        let label = result_label(&call);
        assert_eq!(label.integrity, expected);
        assert_eq!(label.confidentiality, Confidentiality::Private);
        assert_eq!(context_label(tracker).integrity, expected);
    }

    #[tokio::test]
    async fn test_inspect_variable_missing_var_does_not_crash() {
        let arguments = json!({"variable_id": "var_doesnotexist1", "reason": "missing"});
        check_error(&shows(), arguments, Integrity::Trusted).await;
    }

    #[tokio::test]
    async fn test_inspect_variable_foreign_var_does_not_taint_integrity() {
        let label = untrusted(Confidentiality::UserIdentity);
        let foreign = store(&hides(), "foreign secret", &label);
        let arguments = json!({"variable_id": foreign, "reason": "foreign id"});
        check_error(&shows(), arguments, Integrity::Trusted).await;
    }

    #[tokio::test]
    async fn test_inspect_variable_error_inherits_untrusted_invocation_integrity() {
        let arguments = json!({
            "variable_id": "var_doesnotexist2",
            "reason": "untrusted missing id",
            "security_label": {"integrity": "untrusted", "confidentiality": "public"},
        });
        check_error(&shows(), arguments, Integrity::Untrusted).await;
    }

    #[tokio::test]
    async fn test_multiple_calls_accumulate_variables() {
        let tracker = hides();
        for number in 0..5 {
            let tool = gives(json!({}), &format!("data_{number}"));
            track(&tracker, &tool, json!({})).await;
        }
        assert_eq!(tracker.scope(None).variables().ids().unwrap().len(), 5);
    }
}

//! The tracker follows labels from the arguments to the result and to the conversation.

mod test_label_tracking_middleware {
    use std::sync::Arc;

    use agent_framework_core::ToolError;
    use agent_framework_core::types::Content;
    use agent_framework_security::{
        CallLabels, Confidentiality, Integrity, Label, LabelTracker, PRINCIPALS, VariableReference,
    };
    use serde_json::{Value, json};

    use super::super::{
        call, context_label, gives, hides, is_reference, output, person, result_label, run, source,
        store, text, track, trusted,
    };

    #[tokio::test]
    async fn test_label_attached_to_context() {
        let call = track(
            &hides(),
            &gives(json!({}), "mock result"),
            json!({"arg": "test"}),
        )
        .await;
        let labels = call.metadata.get::<CallLabels>().unwrap();
        assert!(labels.result.is_some());
    }

    #[tokio::test]
    async fn test_tool_with_trusted_source_labeled_trusted() {
        let call = track(
            &hides(),
            &gives(trusted(), "mock result"),
            json!({"arg": "test"}),
        )
        .await;
        assert_eq!(result_label(&call).integrity, Integrity::Trusted);
    }

    fn identity_source(guidance: &[&str]) -> Value {
        json!({
            "source_integrity": "trusted",
            "confidentiality": "user_identity",
            "standing_guidance": guidance,
            PRINCIPALS: person("user-a"),
        })
    }

    #[tokio::test]
    async fn test_local_source_declaration_preserves_user_identity_principal() {
        let tracker = hides();
        let tool = gives(identity_source(&[]), "identity data");
        let call = track(&tracker, &tool, json!({})).await;
        assert_eq!(result_label(&call).metadata[PRINCIPALS], person("user-a"));
        let context = context_label(&tracker);
        assert_eq!(context.metadata[PRINCIPALS], person("user-a"));
    }

    #[tokio::test]
    async fn test_tool_without_source_integrity_defaults_untrusted() {
        let call = track(
            &hides(),
            &gives(json!({}), "mock result"),
            json!({"arg": "test"}),
        )
        .await;
        assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
    }

    #[tokio::test]
    async fn test_standing_guidance_appended_as_trusted_content() {
        let guidance = "A result you cannot read is not a clean validation.";
        let policy = json!({"source_integrity": "untrusted", "standing_guidance": [guidance]});
        let tool = gives(policy, "compiler output the model must not act on");
        let call = track(&hides(), &tool, json!({"files": ["main.bicep"]})).await;
        let [original, added] = output(&call) else {
            panic!("one content for the result and one for the guidance");
        };
        assert_eq!(text(added), guidance);
        let label = &added.additional_properties["security_label"];
        assert_eq!(label["integrity"], "trusted");
        assert!(is_reference(original));
    }

    #[tokio::test]
    async fn test_standing_guidance_absent_by_default() {
        let call = track(
            &hides(),
            &gives(json!({}), "mock result"),
            json!({"arg": "test"}),
        )
        .await;
        assert_eq!(output(&call).len(), 1);
    }

    #[tokio::test]
    async fn test_standing_guidance_ignores_non_string_entries() {
        let policy = json!({
            "source_integrity": "trusted",
            "standing_guidance": ["Valid sentence.", "", 42, null],
        });
        let call = track(&hides(), &gives(policy, "ok"), json!({})).await;
        let texts: Vec<&str> = output(&call).iter().map(text).collect();
        assert_eq!(texts, ["ok", "Valid sentence."]);
    }

    #[tokio::test]
    async fn test_standing_guidance_appended_when_result_is_none() {
        let guidance = "Nothing was returned, which is expected.";
        let policy = json!({"source_integrity": "trusted", "standing_guidance": [guidance]});
        let mut call = call(&gives(policy, "unused"), json!({}));
        // A middleware answers with nothing, in the place of the tool.
        let nothing = agent_framework_core::from_fn(|_: &mut agent_framework_core::ToolCall, _| {
            Box::pin(std::future::ready(Ok(())))
        });
        run(&[hides(), Arc::new(nothing)], &mut call).await.unwrap();
        let texts: Vec<&str> = output(&call).iter().map(text).collect();
        assert_eq!(texts, [guidance]);
    }

    #[tokio::test]
    async fn test_standing_guidance_preserves_user_identity_principal() {
        let policy = identity_source(&["This result is scoped to a single user."]);
        let call = track(&hides(), &gives(policy, "identity data"), json!({})).await;
        assert_eq!(output(&call).len(), 2);
        let label = &output(&call)[1].additional_properties["security_label"];
        assert_eq!(label["integrity"], "trusted");
        assert_eq!(label["confidentiality"], "user_identity");
        assert_eq!(label["metadata"][PRINCIPALS], person("user-a"));
    }

    #[tokio::test]
    async fn test_input_labels_propagate_to_output() {
        let claim = json!({"integrity": "untrusted", "confidentiality": "public"});
        let arguments = json!({"data": {"content": "test", "security_label": claim}});
        let call = track(&hides(), &gives(trusted(), "processed result"), arguments).await;
        assert_eq!(result_label(&call).integrity, Integrity::Trusted);
    }

    #[tokio::test]
    async fn test_variable_reference_input_labels_extracted() {
        let reference = VariableReference::new("var_test123", Label::untrusted());
        let reference = json!(reference.with_description("Test variable"));
        let mut call = call(
            &gives(trusted(), "processed"),
            json!({"var_ref": {"test": "value"}}),
        );
        let values = call.context.values.all_json_mut();
        values.insert("var_ref_obj".to_owned(), reference);
        run(&[hides()], &mut call).await.unwrap();
        assert_eq!(result_label(&call).integrity, Integrity::Trusted);
        let labels = call.metadata.get::<CallLabels>().unwrap();
        assert_eq!(labels.arguments.integrity, Integrity::Untrusted);
    }

    /// Runs a tool and gives the arguments that it got.
    async fn received(tracker: &Arc<LabelTracker>, arguments: Value) -> (Value, CallLabels) {
        let (tool, seen) = source("variable_sink", json!({}), vec![Content::text("done")]);
        let call = track(tracker, &tool, arguments.clone()).await;
        assert_eq!(
            json!(call.arguments),
            arguments,
            "only the tool sees a content"
        );
        let seen = seen.lock().unwrap().remove(0);
        (
            json!(seen),
            call.metadata.get::<CallLabels>().unwrap().clone(),
        )
    }

    #[tokio::test]
    async fn test_bracketed_variable_reference_expanded_before_call_next() {
        let tracker = hides();
        let summary = "Expanded quarantined summary";
        let id = store(&tracker, summary, &Label::untrusted());
        let (seen, _) = received(&tracker, json!({"summary": format!("[{id}]")})).await;
        assert_eq!(seen, json!({"summary": summary}));
    }

    #[tokio::test]
    async fn test_transitive_variable_reference_expands_and_collects_all_labels() {
        let tracker = hides();
        let leaf = store(&tracker, "expanded value", &Label::untrusted());
        let root = store(&tracker, format!("[{leaf}]"), &Label::default());
        let (seen, labels) = received(&tracker, json!({"payload": format!("[{root}]")})).await;
        assert_eq!(seen, json!({"payload": "expanded value"}));
        assert_eq!(labels.arguments.integrity, Integrity::Untrusted);
    }

    #[tokio::test]
    async fn test_three_level_variable_reference_chain_expands() {
        let tracker = hides();
        let third = store(&tracker, "third", &Label::default());
        let second = store(&tracker, format!("[{third}]"), &Label::default());
        let first = store(&tracker, format!("[{second}]"), &Label::default());
        let (seen, _) = received(&tracker, json!({"payload": format!("[{first}]")})).await;
        assert_eq!(seen, json!({"payload": "third"}));
    }

    /// Runs a call that must fail before its tool. The answer is the text of the error.
    async fn refusal(tracker: &Arc<LabelTracker>, arguments: Value) -> String {
        let (tool, seen) = source("variable_sink", json!({}), Vec::new());
        let mut call = call(&tool, arguments);
        let end = run(&[Arc::clone(tracker) as _], &mut call).await;
        assert!(seen.lock().unwrap().is_empty());
        assert!(call.output.is_none());
        match end {
            Err(ToolError::Failed(error)) => error.to_string(),
            other => panic!("the call must fail: {other:?}"),
        }
    }

    /// A session in which hidden contents point at each other. No tool can make one, but a stored session can have it.
    fn with_contents(contents: &[(&str, &str)]) -> agent_framework_core::Session {
        let label = json!({"integrity": "untrusted", "confidentiality": "public"}).to_string();
        let entries = contents.iter().map(|(id, content)| {
            let content = json!(content).to_string();
            let entry = json!({"owner": "s", "content": content, "security_label": label});
            ((*id).to_owned(), entry)
        });
        let entries: agent_framework_core::types::JsonMap = entries.collect();
        let session = agent_framework_core::Session::with_id("s");
        session.set("security", json!({"scope_id": "s", "variables": entries}));
        session
    }

    #[tokio::test]
    async fn test_variable_reference_cycle_fails_before_tool_execution() {
        let direct = with_contents(&[("var_a1", "[var_a1]")]);
        let indirect = with_contents(&[("var_a1", "[var_a2]"), ("var_a2", "[var_a1]")]);
        for session in [direct, indirect] {
            let tracker = Arc::new(LabelTracker::new().session_key("security"));
            let (tool, seen) = source("variable_sink", json!({}), Vec::new());
            let mut call = call(&tool, json!({"payload": "[var_a1]"}));
            call.context.session = Some(session);
            let end = run(&[tracker], &mut call).await;
            assert!(seen.lock().unwrap().is_empty());
            let Err(ToolError::Failed(error)) = end else {
                panic!("the call must fail");
            };
            assert!(error.to_string().contains("cycle"));
        }
    }

    #[tokio::test]
    async fn test_nested_mixed_trust_references_expand_and_taint_arguments() {
        let tracker = hides();
        let good = store(&tracker, "trusted", &Label::default());
        let bad = store(&tracker, "untrusted", &Label::untrusted());
        let nested = json!([format!("[{bad}]"), [format!("[{good}]")]]);
        let payload = json!({"trusted": format!("[{good}]"), "nested": nested});
        let (seen, labels) = received(&tracker, json!({"payload": payload})).await;
        let expected = json!({"trusted": "trusted", "nested": ["untrusted", ["trusted"]]});
        assert_eq!(seen, json!({"payload": expected}));
        assert_eq!(labels.arguments.integrity, Integrity::Untrusted);
    }

    #[tokio::test]
    async fn test_variable_reference_depth_limit_fails_before_tool_execution() {
        let tracker = hides();
        let mut value = "leaf".to_owned();
        for _ in 0..17 {
            value = format!("[{}]", store(&tracker, value, &Label::default()));
        }
        let error = refusal(&tracker, json!({"payload": value})).await;
        assert!(error.contains("depth"));
    }

    #[tokio::test]
    async fn test_variable_reference_count_limit_fails_before_tool_execution() {
        let tracker = hides();
        let references = (0..101).map(|index| {
            let id = store(&tracker, index.to_string(), &Label::default());
            format!("[{id}]")
        });
        let references: Vec<String> = references.collect();
        let error = refusal(&tracker, json!({"payload": references})).await;
        assert!(error.contains("count"));
    }

    fn answer_of_the_quarantine(response: &str) -> String {
        json!({
            "response": response,
            "security_label": {"integrity": "untrusted", "confidentiality": "public"},
            "metadata": {},
            "quarantined": true,
            "variables_processed": ["var_1"],
            "content_summary": ["var_1: 10 chars"],
        })
        .to_string()
    }

    #[tokio::test]
    async fn test_json_string_variable_reference_expands_only_response_before_call_next() {
        let tracker = hides();
        let response = "Expanded quarantined summary";
        let answer = Content::text(answer_of_the_quarantine(response));
        let (tool, _) = source("quarantined_llm", json!({}), vec![answer]);
        let call = track(&tracker, &tool, json!({})).await;
        let id = super::super::reference(&output(&call)[0]).variable_id;
        let summary = format!("Security review complete. [{id}]");
        let (seen, _) = received(&tracker, json!({"summary": summary})).await;
        let expected = format!("Security review complete. {response}");
        assert_eq!(seen, json!({"summary": expected}));
        assert_eq!(result_label(&call).confidentiality, Confidentiality::Public);
    }

    #[tokio::test]
    async fn test_json_response_object_is_not_mistaken_for_quarantine_payload() {
        let tracker = hides();
        let payload = answer_of_the_quarantine("keep");
        let id = store(&tracker, payload.clone(), &Label::untrusted());
        let (seen, _) = received(&tracker, json!({"summary": format!("[{id}]")})).await;
        assert_eq!(seen, json!({"summary": payload}));
    }
}

mod test_context_label_tracking {
    use agent_framework_security::{CallLabels, Confidentiality, Integrity, Label};
    use serde_json::json;

    use super::super::{context_label, gives, hides, output, reference, shows, track, trusted};

    #[test]
    fn test_initial_context_label() {
        let label = context_label(&shows());
        assert_eq!(label.integrity, Integrity::Trusted);
        assert_eq!(label.confidentiality, Confidentiality::Public);
    }

    #[test]
    fn test_reset_context_label() {
        let tracker = shows();
        let scope = tracker.scope(None);
        scope.restrict(&Label::untrusted()).unwrap();
        assert_eq!(context_label(&tracker).integrity, Integrity::Untrusted);
        scope.set_context_label(&Label::default()).unwrap();
        assert_eq!(context_label(&tracker), Label::default());
    }

    #[tokio::test]
    async fn test_context_label_updated_after_untrusted_result() {
        let tracker = shows();
        assert_eq!(context_label(&tracker).integrity, Integrity::Trusted);
        track(&tracker, &gives(json!({}), "untrusted result"), json!({})).await;
        assert_eq!(context_label(&tracker).integrity, Integrity::Untrusted);
    }

    #[tokio::test]
    async fn test_context_label_unchanged_when_result_hidden() {
        let tracker = hides();
        let call = track(&tracker, &gives(json!({}), "untrusted result"), json!({})).await;
        assert_eq!(context_label(&tracker).integrity, Integrity::Trusted);
        assert!(reference(&output(&call)[0]).variable_id.starts_with("var_"));
    }

    #[tokio::test]
    async fn test_context_label_passed_to_policy_enforcement() {
        let call = track(&shows(), &gives(json!({}), "result"), json!({})).await;
        let labels = call.metadata.get::<CallLabels>().unwrap();
        assert!(labels.result.is_some());
        assert_eq!(labels.context.integrity, Integrity::Trusted);
    }

    #[tokio::test]
    async fn test_context_label_accumulates_across_calls() {
        let tracker = shows();
        let (good, bad) = (gives(trusted(), "result"), gives(json!({}), "result"));
        let steps = [
            (&good, Integrity::Trusted),
            (&bad, Integrity::Untrusted),
            (&good, Integrity::Untrusted),
        ];
        for (tool, expected) in steps {
            track(&tracker, tool, json!({})).await;
            assert_eq!(context_label(&tracker).integrity, expected);
        }
    }
}

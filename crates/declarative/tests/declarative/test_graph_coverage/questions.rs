mod test_human_input_executors_coverage {
    use agent_framework_declarative::ExternalInputRequest;
    use serde_json::{Value, json};

    use crate::support::flow::run;

    /// The only question of one action.
    async fn asks(action: Value) -> ExternalInputRequest {
        let mut questions = run(json!([action])).await.questions();
        assert_eq!(questions.len(), 1);
        questions.remove(0)
    }

    #[tokio::test]
    async fn test_request_external_input_executor() {
        let request = asks(json!({
            "kind": "RequestExternalInput",
            "requestType": "approval",
            "prompt": {"text": "Please approve this request"},
            "variable": "Local.approvalResult",
            "timeout": 3600,
            "requiredFields": ["approver", "notes"],
            "metadata": {"priority": "high"},
        }));
        let request = request.await;
        assert_eq!(request.request_type, "approval");
        assert_eq!(request.message, "Please approve this request");
        assert_eq!(request.metadata["priority"], "high");
        assert_eq!(
            request.metadata["required_fields"],
            json!(["approver", "notes"])
        );
        assert_eq!(request.metadata["timeout_seconds"], 3600);
    }

    #[tokio::test]
    async fn test_question_executor_with_choices() {
        let request = asks(json!({
            "kind": "Question",
            "question": {"text": "Select an option:"},
            "variable": "Local.selection",
            "choices": [{"value": "a", "label": "Option A"}, {"value": "b"}, "c"],
            "allowFreeText": false,
        }));
        let request = request.await;
        assert_eq!(request.request_type, "question");
        let expected = json!([
            {"value": "a", "label": "Option A"},
            {"value": "b", "label": "b"},
            {"value": "c", "label": "c"},
        ]);
        assert_eq!(request.metadata["choices"], expected);
        assert_eq!(request.metadata["allow_free_text"], false);
    }

    #[tokio::test]
    async fn test_question_executor_reads_nested_question_text() {
        let request = asks(json!({
            "kind": "Question",
            "question": {"text": "What is your name?"},
            "variable": "Local.userName",
            "default": "Guest",
        }));
        let request = request.await;
        assert_eq!(request.message, "What is your name?");
        assert_eq!(request.metadata["output_property"], "Local.userName");
        assert_eq!(request.metadata["default_value"], "Guest");
    }

    #[tokio::test]
    async fn test_question_executor_reads_top_level_alternates() {
        let request = asks(json!({
            "kind": "Question",
            "text": "Legacy question",
            "property": "Local.legacyAnswer",
            "defaultValue": "legacy-default",
        }));
        let request = request.await;
        assert_eq!(request.message, "Legacy question");
        assert_eq!(request.metadata["output_property"], "Local.legacyAnswer");
        assert_eq!(request.metadata["default_value"], "legacy-default");
    }

    #[tokio::test]
    async fn test_request_external_input_reads_nested_prompt_text() {
        let request = asks(json!({
            "kind": "RequestExternalInput",
            "prompt": {"text": "Please approve"},
            "variable": "Local.approved",
            "default": "pending",
        }));
        let request = request.await;
        assert_eq!(request.message, "Please approve");
        assert_eq!(request.metadata["output_property"], "Local.approved");
        assert_eq!(request.metadata["default_value"], "pending");
    }

    #[tokio::test]
    async fn test_request_external_input_reads_top_level_alternates() {
        let request = asks(json!({
            "kind": "RequestExternalInput",
            "message": "Legacy message",
            "property": "Local.legacyApproval",
        }));
        let request = request.await;
        assert_eq!(request.message, "Legacy message");
        assert_eq!(request.metadata["output_property"], "Local.legacyApproval");
    }
}

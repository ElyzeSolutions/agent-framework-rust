//! Which definitions give a workflow.

mod test_workflow_factory_validation {
    use agent_framework_core::Settings;
    use agent_framework_core::telemetry::{FreshProcess, feature_token, features};
    use agent_framework_declarative::WorkflowFactory;

    use crate::support::flow::refused_yaml;

    #[test]
    fn test_missing_actions_raises() {
        let error = refused_yaml("name: test-workflow\ndescription: A test\n");
        assert!(error.to_string().contains("must have 'actions' field"));
    }

    #[test]
    fn test_actions_not_list_raises() {
        let error = refused_yaml("name: test-workflow\nactions: \"not a list\"\n");
        assert!(error.to_string().contains("'actions' must be a list"));
    }

    #[test]
    fn test_action_missing_kind_raises() {
        let error =
            refused_yaml("name: test-workflow\nactions:\n  - path: Local.value\n    value: test\n");
        assert!(error.to_string().contains("missing 'kind' field"));
    }

    #[test]
    fn test_valid_minimal_workflow() {
        let yaml = "name: minimal-workflow\nactions:\n  - kind: SetValue\n    path: Local.result\n    value: done\n";
        let workflow = WorkflowFactory::new().workflow_from_yaml(yaml).unwrap();
        assert_eq!(workflow.name(), "minimal-workflow");
    }

    #[test]
    fn test_valid_workflow_marks_declarative_workflow_used() {
        let _process = FreshProcess::start();
        let settings = Settings::default();
        assert_eq!(feature_token(&settings), None);
        test_valid_minimal_workflow();
        let expected = format!("v1.{:x}", 1_u128 << features::DECLARATIVE_WORKFLOW);
        assert_eq!(feature_token(&settings), Some(expected));
    }
}

mod test_workflow_factory_edge_cases {
    use agent_framework_declarative::WorkflowFactory;
    use agent_framework_testkit::in_time;
    use serde_json::json;

    use crate::support::flow::{refused, refused_yaml, run};

    #[test]
    fn test_empty_actions_list() {
        let error = refused_yaml("name: empty-actions\nactions: []\n");
        assert!(error.to_string().contains("no actions"));
    }

    #[test]
    fn test_unknown_action_kind() {
        let action = json!({"kind": "UnknownActionType", "value": "test"});
        let error = refused(&json!({"name": "unknown-action", "actions": [action]}));
        assert!(error.to_string().contains("Failed to create any executors"));
    }

    #[test]
    fn test_workflow_with_description() {
        let yaml = "name: described-workflow\ndescription: This is a test workflow\nactions:\n  - kind: SetValue\n    path: Local.x\n    value: 1\n";
        let workflow = WorkflowFactory::new().workflow_from_yaml(yaml).unwrap();
        assert_eq!(workflow.name(), "described-workflow");
        assert_eq!(workflow.description(), Some("This is a test workflow"));
    }

    #[tokio::test]
    async fn test_workflow_with_expression_value() {
        let ran = run(json!([
            {"kind": "SetValue", "path": "Local.x", "value": 5},
            {"kind": "SetValue", "path": "Local.y", "value": "=Local.x"},
            {"kind": "SendActivity", "activity": {"text": "=Local.y"}},
        ]));
        assert_eq!(ran.await.outputs(), ["5"]);
    }

    #[tokio::test]
    async fn test_workflow_with_nested_if() {
        let send = json!({"kind": "SendActivity", "activity": {"text": "Nested condition passed"}});
        let inner = json!({"kind": "If", "condition": true, "then": [send]});
        let ran = run(json!([
            {"kind": "SetValue", "path": "Local.level", "value": 2},
            {"kind": "If", "condition": true, "then": [inner]},
        ]));
        assert_eq!(ran.await.outputs(), ["Nested condition passed"]);
    }

    #[tokio::test]
    async fn test_load_from_string_path() {
        let path = std::env::temp_dir().join(format!("declarative-{}.yaml", std::process::id()));
        let yaml = "name: string-path-workflow\nactions:\n  - kind: SetValue\n    path: Local.loaded\n    value: true\n";
        std::fs::write(&path, yaml).unwrap();
        let factory = WorkflowFactory::new();
        let workflow = in_time(factory.workflow_from_file(path.to_str().unwrap())).await;
        std::fs::remove_file(&path).unwrap();
        assert_eq!(workflow.unwrap().name(), "string-path-workflow");
    }
}

mod test_dropped_shapes_are_rejected {
    use serde_json::{Value, json};

    use crate::support::flow::refused;

    fn names(action: Value, field: &str) {
        let error = refused(&json!({"name": "rejected", "actions": [action]}));
        assert!(error.to_string().contains(field), "{error}");
    }

    fn with(field: &str) -> Value {
        let send = |text| json!([{"kind": "SendActivity", "activity": {"text": text}}]);
        json!({
            "kind": "ConditionGroup",
            "conditions": [{"condition": "=Local.x = 1", "actions": send("one")}],
            field: send("other"),
        })
    }

    #[test]
    fn test_condition_group_with_cases_raises() {
        let cases = json!([{"match": "red", "actions": []}]);
        let action = json!({"kind": "ConditionGroup", "value": "=Local.color", "cases": cases});
        names(action, "'conditions'");
    }

    #[test]
    fn test_foreach_with_items_raises() {
        let send = json!({"kind": "SendActivity", "activity": {"text": "hi"}});
        let action = json!({"kind": "Foreach", "items": "=Local.list", "actions": [send]});
        names(action, "'source'");
    }

    #[test]
    fn test_condition_group_with_else_field_raises() {
        names(with("else"), "'elseActions'");
    }

    #[test]
    fn test_condition_group_with_default_field_raises() {
        names(with("default"), "'elseActions'");
    }
}

mod test_question_and_request_external_input_shapes {
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, refused};

    async fn asks(action: Value, message: &str, target: &str) {
        let ran = Flow::of(json!([action])).run(json!({})).await;
        let questions = ran.questions();
        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0].message, message);
        assert_eq!(questions[0].metadata["output_property"], target);
    }

    fn names(action: Value, field: &str) {
        let error = refused(&json!({"actions": [action]}));
        assert!(error.to_string().contains(field), "{error}");
    }

    #[tokio::test]
    async fn test_question_nested_question_text_builds() {
        let action = json!({
            "kind": "Question",
            "question": {"text": "What is your name?"},
            "variable": "Local.userName",
            "default": "Guest",
        });
        asks(action, "What is your name?", "Local.userName").await;
    }

    #[tokio::test]
    async fn test_request_external_input_nested_prompt_text_builds() {
        let action = json!({
            "kind": "RequestExternalInput",
            "prompt": {"text": "Please approve"},
            "variable": "Local.approved",
            "default": "pending",
        });
        asks(action, "Please approve", "Local.approved").await;
    }

    #[test]
    fn test_question_missing_question_raises() {
        names(
            json!({"kind": "Question", "variable": "Local.x"}),
            "'question'",
        );
    }

    #[test]
    fn test_question_missing_variable_raises() {
        names(
            json!({"kind": "Question", "question": {"text": "Hi"}}),
            "'variable'",
        );
    }

    #[test]
    fn test_request_external_input_missing_prompt_raises() {
        names(
            json!({"kind": "RequestExternalInput", "variable": "Local.x"}),
            "'prompt'",
        );
    }

    #[test]
    fn test_request_external_input_missing_variable_raises() {
        let action = json!({"kind": "RequestExternalInput", "prompt": {"text": "Hi"}});
        names(action, "'variable'");
    }

    #[tokio::test]
    async fn test_question_top_level_field_names_accepted() {
        let action = json!({
            "kind": "Question",
            "text": "What is your name?",
            "property": "Local.userName",
            "defaultValue": "Guest",
        });
        asks(action, "What is your name?", "Local.userName").await;
    }

    #[tokio::test]
    async fn test_request_external_input_top_level_field_names_accepted() {
        let action = json!({
            "kind": "RequestExternalInput",
            "message": "Please approve",
            "property": "Local.approved",
        });
        asks(action, "Please approve", "Local.approved").await;
    }
}

mod test_workflow_factory_trigger_format {
    use agent_framework_declarative::WorkflowFactory;

    fn name(id: &str) -> String {
        let yaml = format!(
            "kind: Workflow\ntrigger:\n  kind: OnConversationStart\n{id}  actions:\n    - kind: SetValue\n      path: Local.x\n      value: 1\n"
        );
        let workflow = WorkflowFactory::new().workflow_from_yaml(&yaml).unwrap();
        workflow.name().to_owned()
    }

    #[test]
    fn test_trigger_based_workflow() {
        assert_eq!(name("  id: my_trigger\n"), "my_trigger");
    }

    #[test]
    fn test_trigger_workflow_without_id() {
        assert_eq!(name(""), "declarative_workflow");
    }
}

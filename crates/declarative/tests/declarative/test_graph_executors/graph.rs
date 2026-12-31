mod test_declarative_workflow_builder {
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, refused};

    fn send(id: &str) -> Value {
        json!({"kind": "SendActivity", "id": id, "activity": {"text": id}})
    }

    #[test]
    fn test_all_action_executors_available() {
        let flow = Flow::of(json!([
            {"kind": "SetValue", "path": "Local.x", "value": 1},
            {"kind": "SetVariable", "variable": "Local.x", "value": 1},
            {"kind": "SendActivity", "activity": "x"},
            {"kind": "InvokeAzureAgent", "agent": "x"},
            {"kind": "Question", "question": "x", "variable": "Local.x"},
            {"kind": "EndWorkflow"},
        ]));
        assert_eq!(flow.ids().len(), 7);
    }

    #[test]
    fn test_build_empty_workflow() {
        let error = refused(&json!({"name": "empty_workflow", "actions": []}));
        assert!(
            error
                .to_string()
                .contains("Cannot build workflow with no actions")
        );
    }

    #[test]
    fn test_build_simple_workflow() {
        let set = json!({"kind": "SetValue", "id": "set_count", "path": "Local.count", "value": 1});
        let flow = Flow::of(json!([send("greet"), set]));
        assert_eq!(flow.ids(), ["_workflow_entry", "greet", "set_count"]);
        assert_eq!(
            flow.edges(),
            [("greet", "set_count"), ("_workflow_entry", "greet")]
        );
    }

    #[test]
    fn test_build_workflow_with_if() {
        let flow = Flow::of(json!([{
            "kind": "If",
            "id": "check_flag",
            "condition": "=Local.flag",
            "then": [send("say_yes")],
            "else": [send("say_no")],
        }]));
        let expected = [
            ("check_flag_eval", "say_yes"),
            ("check_flag_eval", "say_no"),
            ("_workflow_entry", "check_flag_eval"),
        ];
        assert_eq!(flow.edges(), expected);
    }

    #[test]
    fn test_build_workflow_with_foreach() {
        let flow = Flow::of(json!([{
            "kind": "Foreach",
            "id": "process_items",
            "source": "=Local.items",
            "itemName": "item",
            "actions": [send("show_item")],
        }]));
        let expected = [
            ("process_items_init", "show_item"),
            ("show_item", "process_items_next"),
            ("process_items_next", "show_item"),
            ("process_items_init", "process_items_exit"),
            ("process_items_next", "process_items_exit"),
            ("_workflow_entry", "process_items_init"),
        ];
        assert_eq!(flow.edges(), expected);
    }

    #[test]
    fn test_build_workflow_with_condition_group() {
        let flow = Flow::of(json!([{
            "kind": "ConditionGroup",
            "id": "check_status",
            "conditions": [
                {"condition": "=Local.status = \"active\"", "actions": [send("say_active")]},
                {"condition": "=Local.status = \"pending\"", "actions": [send("say_pending")]},
            ],
            "elseActions": [send("say_unknown")],
        }]));
        let expected = [
            ("check_status_eval", "say_active"),
            ("check_status_eval", "say_pending"),
            ("check_status_eval", "say_unknown"),
            ("_workflow_entry", "check_status_eval"),
        ];
        assert_eq!(flow.edges(), expected);
    }
}

#![expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]

mod test_builder_control_flow_creation {
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, refused};

    fn send(id: &str) -> Value {
        json!({"kind": "SendActivity", "id": id, "activity": {"text": id}})
    }

    fn in_loop(action: Value) -> Flow {
        Flow::of(json!([{
            "kind": "Foreach",
            "id": "foreach",
            "source": "=Local.items",
            "actions": [action],
        }]))
    }

    #[track_caller]
    fn needs_a_loop(kind: &str) {
        let expected = format!("{kind} action can only be used inside a Foreach loop");
        let alone = json!([{"kind": kind}]);
        let in_branch = json!([{"kind": "If", "condition": true, "then": [{"kind": kind}]}]);
        for actions in [alone, in_branch] {
            let error = refused(&json!({"name": "test_workflow", "actions": actions}));
            assert!(error.to_string().contains(&expected), "{error}");
        }
    }

    #[test]
    fn test_create_goto_reference() {
        let goto = json!({"kind": "GotoAction", "target": "some_target_action", "id": "goto_test"});
        let flow = Flow::of(json!([goto, send("some_target_action")]));
        assert!(flow.edges().contains(&("goto_test", "some_target_action")));
    }

    #[test]
    fn test_create_goto_reference_auto_id() {
        let goto = json!({"kind": "GotoAction", "target": "target_action"});
        let flow = Flow::of(json!([goto, send("target_action")]));
        assert!(
            flow.ids()
                .iter()
                .any(|id| id.contains("goto_target_action"))
        );
    }

    #[test]
    fn test_create_goto_reference_no_target() {
        let error = refused(&json!({"actions": [send("one"), {"kind": "GotoAction"}]}));
        assert!(error.to_string().contains("GotoAction"), "{error}");
        assert!(
            error.to_string().contains("missing required field"),
            "{error}"
        );
    }

    #[test]
    fn test_goto_invalid_target_raises_error() {
        let goto = json!({"kind": "GotoAction", "target": "non_existent_action"});
        let error = refused(&json!({"actions": [send("action1"), goto]}));
        assert!(error.to_string().contains("non_existent_action"));
        assert!(error.to_string().contains("not found"));
    }

    #[test]
    fn test_create_break_executor() {
        let flow = in_loop(json!({"kind": "BreakLoop", "id": "break_test"}));
        assert!(flow.edges().contains(&("break_test", "foreach_next")));
    }

    #[test]
    fn test_create_break_executor_no_loop_context() {
        needs_a_loop("BreakLoop");
    }

    #[test]
    fn test_create_continue_executor() {
        let flow = in_loop(json!({"kind": "ContinueLoop", "id": "continue_test"}));
        assert!(flow.edges().contains(&("continue_test", "foreach_next")));
    }

    #[test]
    fn test_create_continue_executor_no_loop_context() {
        needs_a_loop("ContinueLoop");
    }
}

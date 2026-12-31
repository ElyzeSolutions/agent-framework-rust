#![expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]

//! What comes after a branch.

mod test_builder_edge_wiring {
    use serde_json::{Value, json};

    use crate::support::flow::Flow;

    fn send(id: &str) -> Value {
        json!({"kind": "SendActivity", "id": id, "activity": {"text": id}})
    }

    fn repeat(body: Value) -> Flow {
        Flow::of(json!([
            {"kind": "SetValue", "id": "set_items", "path": "Local.items", "value": ["A", "B"]},
            {"kind": "Foreach", "id": "loop", "source": "=Local.items", "itemName": "item", "actions": body},
        ]))
    }

    /// The nodes that lead to `after`, which comes after a condition with this branch.
    fn before_after(branch: Value) -> Vec<String> {
        let check = json!({"kind": "If", "id": "check", "condition": "=Local.x", "then": branch});
        let flow = Flow::of(json!([send("source"), check, send("after")]));
        let edges = flow.edges().into_iter();
        let edges = edges.filter(|(_, target)| *target == "after");
        edges.map(|(source, _)| source.to_owned()).collect()
    }

    #[test]
    fn test_foreach_advance_edge_wired_from_last_body_action() {
        let flow = repeat(json!([send("step_1"), send("step_2"), send("step_3")]));
        let edges = flow.edges();
        assert!(edges.contains(&("step_3", "loop_next")));
        assert!(!edges.contains(&("step_1", "loop_next")));
        assert!(!edges.contains(&("step_2", "loop_next")));
        assert!(edges.contains(&("step_1", "step_2")));
        assert!(edges.contains(&("step_2", "step_3")));
    }

    #[test]
    fn test_foreach_advance_edge_skipped_for_terminator_body() {
        let flow = repeat(json!([send("step_1"), {"kind": "BreakLoop", "id": "stop"}]));
        let edges = flow.edges();
        let stops = edges.iter().filter(|edge| **edge == ("stop", "loop_next"));
        assert_eq!(stops.count(), 1);
        assert!(!edges.contains(&("step_1", "loop_next")));
    }

    #[test]
    fn test_foreach_advance_edge_with_if_as_last_body_action() {
        let check = json!({
            "kind": "If",
            "id": "check",
            "condition": "=Local.item = \"A\"",
            "then": [send("then_action")],
            "else": [send("else_action")],
        });
        let flow = repeat(json!([send("step_1"), check]));
        let edges = flow.edges();
        assert!(edges.contains(&("then_action", "loop_next")));
        assert!(edges.contains(&("else_action", "loop_next")));
        assert!(!edges.contains(&("step_1", "loop_next")));
    }

    #[test]
    fn test_wire_to_target_with_if_structure() {
        let check = json!({"kind": "If", "id": "check", "condition": true, "then": [send("then")]});
        let flow = Flow::of(json!([send("source"), check]));
        assert!(flow.edges().contains(&("source", "check_eval")));
    }

    #[test]
    fn test_wire_to_target_normal_executor() {
        let flow = Flow::of(json!([send("source"), send("target")]));
        assert!(flow.edges().contains(&("source", "target")));
    }

    #[test]
    fn test_collect_all_exits_for_nested_structure() {
        let inner = json!({
            "kind": "If",
            "id": "inner",
            "condition": "=Local.y",
            "then": [send("exit1")],
            "else": [send("exit2")],
        });
        let sources = before_after(json!([inner]));
        assert_eq!(sources.len(), 3);
        for source in ["exit1", "exit2", "check_else_pass"] {
            assert!(sources.iter().any(|one| one == source), "{sources:?}");
        }
    }

    #[test]
    fn test_collect_all_exits_for_simple_executor() {
        assert_eq!(
            before_after(json!([send("test")])),
            ["test", "check_else_pass"]
        );
    }

    #[test]
    fn test_get_branch_exit_with_chain() {
        let branch = json!([send("e1"), send("e2"), send("e3")]);
        assert_eq!(before_after(branch), ["e3", "check_else_pass"]);
    }

    #[test]
    fn test_get_branch_exit_none() {
        assert_eq!(before_after(json!([])), ["check_eval", "check_else_pass"]);
    }

    #[test]
    fn test_get_branch_exit_returns_none_for_goto_terminator() {
        let goto = json!({"kind": "GotoAction", "id": "goto_source", "actionId": "source"});
        assert_eq!(before_after(json!([goto])), ["check_else_pass"]);
    }

    #[test]
    fn test_get_branch_exit_returns_none_for_end_workflow_terminator() {
        let end = json!({"kind": "EndWorkflow", "id": "end"});
        assert_eq!(before_after(json!([end])), ["check_else_pass"]);
    }

    #[test]
    fn test_get_branch_exit_returns_none_for_goto_in_chain() {
        let goto = json!({"kind": "GotoAction", "id": "goto_source", "actionId": "source"});
        assert_eq!(
            before_after(json!([send("msg"), goto])),
            ["check_else_pass"]
        );
    }

    #[test]
    fn test_get_branch_exit_returns_executor_for_non_terminator() {
        let branch = json!([send("e1"), send("e2")]);
        assert_eq!(before_after(branch), ["e2", "check_else_pass"]);
    }
}

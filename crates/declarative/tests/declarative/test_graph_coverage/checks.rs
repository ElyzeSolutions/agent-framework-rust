#![expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]

mod test_builder_validation {
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, refused};

    fn send(id: &str) -> Value {
        json!({"kind": "SendActivity", "id": id, "activity": {"text": id}})
    }

    /// The error of these actions has all these texts.
    #[track_caller]
    fn refuses(actions: Value, texts: &[&str]) {
        let error = refused(&json!({"name": "test_workflow", "actions": actions})).to_string();
        for text in texts {
            assert!(error.contains(text), "{error}");
        }
    }

    #[test]
    fn test_duplicate_explicit_action_id_raises_error() {
        let actions = json!([send("my_action"), send("my_action")]);
        refuses(actions, &["Duplicate action ID 'my_action'"]);
    }

    #[test]
    fn test_duplicate_id_in_nested_actions() {
        let check = json!({
            "kind": "If",
            "condition": "=true",
            "then": [send("shared_id")],
            "else": [send("shared_id")],
        });
        refuses(json!([check]), &["Duplicate action ID 'shared_id'"]);
    }

    #[test]
    fn test_missing_required_field_sendactivity() {
        let texts = ["SendActivity", "missing required field", "activity"];
        refuses(json!([{"kind": "SendActivity"}]), &texts);
    }

    #[test]
    fn test_missing_required_field_setvalue() {
        refuses(
            json!([{"kind": "SetValue", "value": "test"}]),
            &["SetValue", "path"],
        );
    }

    #[test]
    fn test_setvalue_accepts_alternate_variable_field() {
        let action = json!({"kind": "SetValue", "variable": {"path": "Local.x"}, "value": "test"});
        assert_eq!(Flow::of(json!([action])).ids().len(), 2);
    }

    #[test]
    fn test_missing_required_field_foreach() {
        let repeat = json!({"kind": "Foreach", "actions": [send("hi")]});
        refuses(json!([repeat]), &["Foreach", "source"]);
    }

    #[test]
    fn test_self_referencing_goto_raises_error() {
        let goto = json!({"id": "loop", "kind": "GotoAction", "actionId": "loop"});
        refuses(json!([goto]), &["loop", "self-referencing"]);
    }

    #[test]
    fn test_validation_in_condition_group_branches() {
        let branch = |choice: &str| {
            let condition = format!("=Local.choice = \"{choice}\"");
            json!({"condition": condition, "actions": [send("dup")]})
        };
        let group = json!({"kind": "ConditionGroup", "conditions": [branch("a"), branch("b")]});
        refuses(json!([group]), &["Duplicate action ID 'dup'"]);
    }

    #[test]
    fn test_validation_in_foreach_body() {
        let body = json!([{"kind": "SendActivity"}]);
        let repeat = json!({"kind": "Foreach", "source": "=Local.items", "actions": body});
        refuses(json!([repeat]), &["SendActivity", "activity"]);
    }
}

#![expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]

mod test_declarative_workflow_state_extended {
    use agent_framework_core::types::ErrorKind;
    use agent_framework_declarative::{Record, WorkflowState};
    use serde_json::json;

    use crate::support::{gives, state};

    fn with_query() -> WorkflowState {
        WorkflowState::new(Record::new().with("query", "test")).unwrap()
    }

    #[track_caller]
    fn keeps(path: &str, value: serde_json::Value) {
        let mut state = with_query();
        state.set(path, &value).unwrap();
        assert_eq!(state.get(path).unwrap().to_json(), value);
    }

    #[track_caller]
    fn refuses(path: &str, text: &str) {
        let error = with_query().set(path, "x").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.to_string().contains(text), "{error}");
    }

    #[test]
    fn test_get_with_local_namespace() {
        keeps("Local.myVar", json!("value123"));
    }

    #[test]
    fn test_get_with_system_namespace() {
        keeps("System.ConversationId", json!("conv-123"));
    }

    #[test]
    fn test_get_with_workflow_namespace() {
        let state = with_query();
        assert_eq!(
            state.get("Workflow.Inputs.query").unwrap().to_json(),
            "test"
        );
    }

    #[test]
    fn test_get_with_inputs_shorthand() {
        assert_eq!(
            with_query().inputs().get("query").unwrap().to_json(),
            "test"
        );
    }

    #[test]
    fn test_get_agent_namespace() {
        keeps("Agent.response", json!("Hello!"));
    }

    #[test]
    fn test_get_conversation_namespace() {
        keeps(
            "Conversation.messages",
            json!([{"role": "user", "text": "hi"}]),
        );
    }

    #[test]
    fn test_get_custom_namespace() {
        keeps("myns.value", json!(42));
    }

    #[test]
    fn test_set_with_local_namespace() {
        keeps("Local.myVar", json!({"inner": [1, 2]}));
    }

    #[test]
    fn test_set_with_system_namespace() {
        keeps("System.ConversationId", json!("conv-456"));
    }

    #[test]
    fn test_set_workflow_outputs() {
        let state = state(json!({"Workflow.Outputs.result": "done"}));
        assert_eq!(state.outputs().to_json()["result"], "done");
    }

    #[test]
    fn test_set_workflow_inputs_raises_error() {
        refuses("Workflow.Inputs.query", "Cannot modify Workflow.Inputs");
    }

    #[test]
    fn test_set_workflow_directly_raises_error() {
        refuses("Workflow", "Cannot set 'Workflow' directly");
    }

    #[test]
    fn test_set_unknown_workflow_subnamespace_raises_error() {
        refuses("Workflow.unknown.field", "Unknown Workflow namespace");
    }

    #[test]
    fn test_set_creates_custom_namespace() {
        keeps("myns.field.nested", json!("value"));
    }

    #[test]
    fn test_set_cannot_replace_entire_namespace() {
        refuses("turn", "Cannot replace entire namespace");
    }

    #[test]
    fn test_append_to_nonlist_raises_error() {
        let mut state = state(json!({"Local.scalar": "string value"}));
        let error = state.append("Local.scalar", "new item").unwrap_err();
        assert!(error.to_string().contains("Cannot append to non-list"));
    }

    #[test]
    fn test_eval_empty_string() {
        gives(&state(json!({})), "", "");
    }

    #[test]
    fn test_eval_simple_and_operator() {
        let mut state = state(json!({"Local.a": true, "Local.b": false}));
        gives(&state, "=Local.a And Local.b", false);
        state.set("Local.b", true).unwrap();
        gives(&state, "=Local.a And Local.b", true);
    }

    #[test]
    fn test_eval_simple_or_operator() {
        let mut state = state(json!({"Local.a": true, "Local.b": false}));
        gives(&state, "=Local.a Or Local.b", true);
        state.set("Local.a", false).unwrap();
        gives(&state, "=Local.a Or Local.b", false);
    }

    #[test]
    fn test_eval_negation() {
        gives(&state(json!({"Local.flag": true})), "=!Local.flag", false);
    }

    #[test]
    fn test_eval_not_function() {
        gives(
            &state(json!({"Local.flag": true})),
            "=Not(Local.flag)",
            false,
        );
    }

    #[test]
    fn test_eval_comparison_operators() {
        let state = state(json!({"Local.x": 5, "Local.y": 10}));
        gives(&state, "=Local.x < Local.y", true);
        gives(&state, "=Local.x > Local.y", false);
        gives(&state, "=Local.x <= 5", true);
        gives(&state, "=Local.x >= 5", true);
        gives(&state, "=Local.x <> Local.y", true);
        gives(&state, "=Local.x = 5", true);
    }

    #[test]
    fn test_eval_arithmetic_operators() {
        let state = state(json!({"Local.x": 10, "Local.y": 3}));
        gives(&state, "=Local.x + Local.y", 13);
        gives(&state, "=Local.x - Local.y", 7);
        gives(&state, "=Local.x * Local.y", 30);
        gives(&state, "=Round(Local.x / Local.y, 3) = 3.333", true);
    }

    #[test]
    fn test_eval_string_literal() {
        gives(&state(json!({})), "=\"hello world\"", "hello world");
    }

    #[test]
    fn test_eval_float_literal() {
        let value = state(json!({})).eval("=3.25").unwrap();
        assert_eq!(value.to_json(), json!(3.25));
    }

    #[test]
    fn test_eval_variable_reference_with_namespace_mappings() {
        let mut state = with_query();
        state.set("Local.myVar", "localValue").unwrap();
        gives(&state, "=Local.myVar", "localValue");
        gives(&state, "=Workflow.Inputs.query", "test");
    }

    #[test]
    fn test_eval_if_expression_with_dict() {
        let state = state(json!({"Local.name": "Alice"}));
        let value = json!({"greeting": "=Local.name", "static": "hello"});
        let value = state.eval_all(&value.into()).unwrap();
        assert_eq!(
            value.to_json(),
            json!({"greeting": "Alice", "static": "hello"})
        );
    }

    #[test]
    fn test_eval_if_expression_with_list() {
        let state = state(json!({"Local.x": 10}));
        let value = state.eval_all(&json!(["=Local.x", "static", "=5"]).into());
        assert_eq!(value.unwrap().to_json(), json!([10, "static", 5]));
    }

    #[test]
    fn test_interpolate_string_with_local_vars() {
        let state = state(json!({"Local.TicketId": "TKT-001", "Local.TeamName": "Support"}));
        let text = state.interpolate("Created ticket #{Local.TicketId} for team {Local.TeamName}");
        assert_eq!(text.unwrap(), "Created ticket #TKT-001 for team Support");
    }

    #[test]
    fn test_interpolate_string_with_system_vars() {
        let state = state(json!({"System.ConversationId": "conv-789"}));
        let text = state.interpolate("Conversation: {System.ConversationId}");
        assert_eq!(text.unwrap(), "Conversation: conv-789");
    }

    #[test]
    fn test_interpolate_string_with_none_value() {
        let text = state(json!({})).interpolate("Value: {Local.Missing}");
        assert_eq!(text.unwrap(), "Value: ");
    }
}

mod test_declarative_workflow_state_conversation_id_init {
    use agent_framework_declarative::WorkflowState;
    use serde_json::json;

    use crate::support::state;

    fn id(state: &WorkflowState) -> String {
        let id = state.get("System.ConversationId").unwrap();
        id.as_text().unwrap().to_owned()
    }

    #[test]
    fn test_conversation_id_is_not_default() {
        let id = id(&state(json!({})));
        assert_ne!(id, "default");
        assert_eq!((id.len(), id.matches('-').count()), (36, 4));
    }

    #[test]
    fn test_conversations_dict_initialized() {
        let state = state(json!({}));
        let id = id(&state);
        let conversations = state.get("System.conversations").unwrap().to_json();
        assert_eq!(conversations[&id], json!({"id": id, "messages": []}));
    }

    #[test]
    fn test_each_initialize_generates_unique_id() {
        assert_ne!(id(&state(json!({}))), id(&state(json!({}))));
    }
}

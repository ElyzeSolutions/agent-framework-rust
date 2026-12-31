use agent_framework_ag_ui::{TOOL_RESULT_DISPLAY, TOOL_RESULT_STATE};

use super::super::support::*;

mod test_state_update_helper {
    use super::*;

    #[test]
    fn test_builds_text_content_with_state_marker() {
        let c = state_update("done", &json!({"weather": {"temp": 14}}));
        assert_eq!(c["type"], "text");
        assert_eq!(c["text"], "done");
        assert_eq!(
            c["additional_properties"],
            json!({TOOL_RESULT_STATE: {"weather": {"temp": 14}}})
        );
    }

    #[test]
    fn test_builds_text_content_with_display_marker() {
        let c = shown_result("14°C, foggy", json!({"temp": 14, "conditions": "foggy"}));
        assert_eq!(c["type"], "text");
        assert_eq!(c["text"], "14°C, foggy");
        assert_eq!(len(&c["additional_properties"]), 1);
        assert_eq!(
            loads(&c["additional_properties"][TOOL_RESULT_DISPLAY]),
            json!({"temp": 14, "conditions": "foggy"})
        );
    }

    #[test]
    fn test_empty_text_is_allowed() {
        let c = state_update("", &json!({"steps": ["a", "b"]}));
        assert_eq!(c["text"], "");
        assert_eq!(
            c["additional_properties"][TOOL_RESULT_STATE],
            json!({"steps": ["a", "b"]})
        );
    }

    #[test]
    fn test_state_is_copied_defensively() {
        let mut caller_state = json!({"weather": {"temp": 14}});
        let c = state_update("ok", &caller_state);
        caller_state["weather"]["temp"] = json!(99);
        assert!(has(&c["additional_properties"], TOOL_RESULT_STATE));
        let inner = &c["additional_properties"][TOOL_RESULT_STATE];
        assert_ne!(*inner, caller_state);
    }

    #[test]
    fn test_tool_result_without_text_falls_back_to_display_payload() {
        let c = shown_result("", json!({"temp": 14, "conditions": "foggy"}));
        assert_eq!(
            loads(&c["text"]),
            json!({"temp": 14, "conditions": "foggy"})
        );
        assert_eq!(c["additional_properties"][TOOL_RESULT_DISPLAY], c["text"]);
    }

    #[test]
    fn test_string_tool_result_is_not_json_encoded_again() {
        let c = shown_result("Weather summary", "{\"temp\":14}");
        assert_eq!(c["text"], "Weather summary");
        assert_eq!(
            c["additional_properties"][TOOL_RESULT_DISPLAY],
            "{\"temp\":14}"
        );
    }
}

mod test_extract_tool_result_state {
    use super::*;

    /// `_extract_tool_result_state`
    fn state_of(content: &Value) -> Value {
        let events = Flow::new().emit(content);
        of_type(&events, "STATE_SNAPSHOT")
            .get(0)
            .map_or(Value::Null, |event| event["snapshot"].clone())
    }

    #[test]
    fn test_returns_none_for_plain_string_result() {
        let content = function_result("c1", json!("plain"));
        assert!(state_of(&content).is_null());
    }

    #[test]
    fn test_extracts_state_from_inner_item() {
        let tool_return = state_update("hi", &json!({"k": 1}));
        let content = function_result("c1", json!([tool_return]));
        assert_eq!(state_of(&content), json!({"k": 1}));
    }

    #[test]
    fn test_extracts_state_from_outer_additional_properties() {
        let content = joined(&[
            function_result("c1", json!("hi")),
            json!({"additional_properties": {TOOL_RESULT_STATE: {"k": 1}}}),
        ]);
        assert_eq!(state_of(&content), json!({"k": 1}));
    }

    #[test]
    fn test_merges_multiple_items() {
        let a = state_update("a", &json!({"k": 1, "shared": "from_a"}));
        let b = state_update("b", &json!({"shared": "from_b", "extra": true}));
        let content = function_result("c1", json!([a, b]));
        let merged = state_of(&content);
        assert_eq!(merged, json!({"k": 1, "shared": "from_b", "extra": true}));
    }

    #[test]
    fn test_ignores_non_dict_marker_value() {
        let bad = json!({
            "type": "text",
            "text": "hi",
            "additional_properties": {TOOL_RESULT_STATE: "not-a-dict"},
        });
        let content = function_result("c1", json!([bad]));
        assert!(state_of(&content).is_null());
    }
}

mod test_emit_mcp_tool_result_with_state {
    use super::*;

    #[test]
    fn test_mcp_tool_result_emits_state_snapshot_from_additional_properties() {
        let content = joined(&[
            mcp_result("mcp_1", json!("server result")),
            json!({"additional_properties": {TOOL_RESULT_STATE: {"mcp_ok": true}}}),
        ]);
        let mut flow = Flow::new();
        flow.open("mcp_1", "mcp_tool");
        let events = flow.emit(&content);
        let event_types = json!(types(&events));
        assert!(has(&event_types, "TOOL_CALL_END"));
        assert!(has(&event_types, "TOOL_CALL_RESULT"));
        assert!(has(&event_types, "STATE_SNAPSHOT"));
        assert_eq!(flow.state(), json!({"mcp_ok": true}));
    }

    #[test]
    fn test_mcp_tool_result_without_state_emits_no_snapshot() {
        let content = mcp_result("mcp_1", json!("server result"));
        let mut flow = Flow::new();
        let events = flow.emit(&content);
        assert!(items(&events).all(|e| e["type"] != "STATE_SNAPSHOT"));
    }
}

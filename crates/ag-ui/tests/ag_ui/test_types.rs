use agent_framework_ag_ui::{PredictState, RunInput};

use super::support::*;

/// The keys are a part of the public form: a setting of the server and the event `PredictState` have them.
mod test_predict_state_config {
    use super::*;

    fn round_trip(config: &Value) {
        let rule: PredictState = serde_json::from_value(config.clone()).unwrap();
        assert_eq!(serde_json::to_value(rule).unwrap(), *config);
    }

    #[test]
    fn test_predict_state_config_creation() {
        let config =
            json!({"state_key": "document", "tool": "write_document", "tool_argument": "content"});
        round_trip(&config);
        let rule = PredictState::new("document", "write_document", "content");
        assert_eq!(serde_json::to_value(rule).unwrap(), config);
    }

    #[test]
    fn test_predict_state_config_with_none_tool_argument() {
        round_trip(&json!({"state_key": "status", "tool": "update_status", "tool_argument": null}));
    }

    #[test]
    fn test_predict_state_config_type_validation() {
        for wrong in [
            json!({"state_key": 1, "tool": "test_tool", "tool_argument": "arg"}),
            json!({"state_key": "test", "tool": null, "tool_argument": "arg"}),
            json!({"state_key": "test", "tool": "test_tool", "tool_argument": 1}),
        ] {
            assert!(serde_json::from_value::<PredictState>(wrong).is_err());
        }
        round_trip(&json!({"state_key": "test", "tool": "test_tool", "tool_argument": "arg"}));
    }
}

mod test_agui_request {
    use super::*;

    /// `AGUIRequest.model_validate`, and the fields as JSON.
    fn request(body: &Value) -> Value {
        as_json(serde_json::from_value::<RunInput>(body.clone()).expect("a request"))
    }

    #[test]
    fn test_agui_request_minimal() {
        let request = request(&json!({"messages": [{"role": "user", "content": "Hello"}]}));
        assert_eq!(len(&request["messages"]), 1);
        assert_eq!(request["messages"][0]["content"], "Hello");
        assert!(request["run_id"].is_null());
        assert!(request["thread_id"].is_null());
        assert!(request["state"].is_null());
        assert!(request["tools"].is_null());
        assert!(request["context"].is_null());
        assert!(request["forwarded_props"].is_null());
        assert!(request["parent_run_id"].is_null());
    }

    #[test]
    fn test_agui_request_all_fields() {
        let request = request(&json!({
            "messages": [{"role": "user", "content": "Hello"}],
            "run_id": "run-123",
            "thread_id": "thread-456",
            "state": {"counter": 0},
            "tools": [{"name": "search", "description": "Search tool"}],
            "context": [{"type": "document", "content": "Some context"}],
            "forwarded_props": {"custom_key": "custom_value"},
            "parent_run_id": "parent-run-789",
        }));
        assert_eq!(request["run_id"], "run-123");
        assert_eq!(request["thread_id"], "thread-456");
        assert_eq!(request["state"], json!({"counter": 0}));
        assert_eq!(
            request["tools"],
            json!([{"name": "search", "description": "Search tool"}])
        );
        assert_eq!(
            request["context"],
            json!([{"type": "document", "content": "Some context"}])
        );
        assert_eq!(
            request["forwarded_props"],
            json!({"custom_key": "custom_value"})
        );
        assert_eq!(request["parent_run_id"], "parent-run-789");
    }

    #[test]
    fn test_agui_request_camel_case_aliases() {
        let request = request(&json!({
            "messages": [{"role": "user", "content": "Hello"}],
            "runId": "run-camel-1",
            "threadId": "thread-camel-1",
            "forwardedProps": {"k": "v"},
            "parentRunId": "parent-camel-1",
        }));
        assert_eq!(request["run_id"], "run-camel-1");
        assert_eq!(request["thread_id"], "thread-camel-1");
        assert_eq!(request["forwarded_props"], json!({"k": "v"}));
        assert_eq!(request["parent_run_id"], "parent-camel-1");
    }

    #[test]
    fn test_agui_request_model_dump_excludes_none() {
        let request = request(&json!({
            "messages": [{"role": "user", "content": "test"}],
            "tools": [{"name": "my_tool"}],
            "context": [{"id": "ctx1"}],
        }));
        let dumped = request.clone();
        assert!(has(&dumped, "messages"));
        assert!(has(&dumped, "tools"));
        assert!(has(&dumped, "context"));
        assert!(!has(&dumped, "run_id"));
        assert!(!has(&dumped, "thread_id"));
        assert!(!has(&dumped, "state"));
        assert!(!has(&dumped, "forwarded_props"));
        assert!(!has(&dumped, "parent_run_id"));
    }

    #[test]
    fn test_agui_request_model_dump_includes_all_set_fields() {
        let request = request(&json!({
            "messages": [{"role": "user", "content": "test"}],
            "tools": [{"name": "client_tool", "parameters": {"type": "object"}}],
            "context": [{"type": "snippet", "content": "code here"}],
            "forwarded_props": {"auth_token": "secret", "user_id": "user-1"},
            "parent_run_id": "parent-456",
        }));
        let dumped = request.clone();
        assert_eq!(
            dumped["tools"],
            json!([{"name": "client_tool", "parameters": {"type": "object"}}])
        );
        assert_eq!(
            dumped["context"],
            json!([{"type": "snippet", "content": "code here"}])
        );
        assert_eq!(
            dumped["forwarded_props"],
            json!({"auth_token": "secret", "user_id": "user-1"})
        );
        assert_eq!(dumped["parent_run_id"], "parent-456");
    }

    #[test]
    fn test_agui_request_available_interrupts_alias_round_trip() {
        let request = request(&json!({
            "messages": [{"role": "user", "content": "Hello"}],
            "availableInterrupts": [{"id": "req_1", "reason": "input_required", "message": "Choose"}],
        }));
        assert!(!request["available_interrupts"].is_null());
        assert_eq!(request["available_interrupts"][0]["id"], "req_1");
        assert_eq!(
            request["available_interrupts"][0]["reason"],
            "input_required"
        );
        let dumped = request.clone();
        assert_eq!(
            dumped["available_interrupts"],
            json!([{"id": "req_1", "reason": "input_required", "message": "Choose"}])
        );
        assert!(!has(&dumped, "availableInterrupts"));
    }

    #[test]
    fn test_agui_request_resume_accepts_canonical_entries() {
        let request = request(&json!({
            "messages": [{"role": "user", "content": "Hello"}],
            "resume": [{"interruptId": "req_1", "status": "resolved", "payload": {"approved": true}}],
        }));
        assert!(!request["resume"].is_null());
        assert_eq!(request["resume"][0]["interruptId"], "req_1");
        assert_eq!(request["resume"][0]["status"], "resolved");
        assert_eq!(request["resume"][0]["payload"], json!({"approved": true}));
    }

    #[test]
    fn test_agui_request_resume_schema_advertises_canonical_entries() {
        let schema = as_json(schemars::schema_for!(RunInput));
        let resume_schema = schema["properties"]["resume"].clone();
        assert!(has(&resume_schema["type"], "array"));
        assert_eq!(
            resume_schema["items"],
            json!({"$ref": "#/$defs/ResumeEntry"})
        );
    }

    #[test]
    fn test_agui_request_resume_accepts_legacy_object_shapes() {
        let request = request(&json!({
            "messages": [{"role": "user", "content": "Hello"}],
            "resume": {"interrupts": [{"id": "req_1", "value": {"approved": true}}]},
        }));
        assert!(!request["resume"].is_null());
        assert_eq!(request["resume"][0]["interruptId"], "req_1");
        assert_eq!(request["resume"][0]["status"], "resolved");
        assert_eq!(request["resume"][0]["payload"], json!({"approved": true}));
    }

    #[test]
    fn test_agui_request_resume_accepts_legacy_single_entry_mapping() {
        let request = request(&json!({
            "messages": [{"role": "user", "content": "Hello"}],
            "resume": {"toolCallId": "call_1", "approved": true},
        }));
        assert!(!request["resume"].is_null());
        assert_eq!(request["resume"][0]["interruptId"], "call_1");
        assert_eq!(request["resume"][0]["status"], "resolved");
        assert_eq!(request["resume"][0]["payload"], json!({"approved": true}));
    }

    #[test]
    fn test_agui_request_resume_rejects_malformed_shape() {
        let body = json!({
            "messages": [{"role": "user", "content": "Hello"}],
            "resume": {"unexpected": "shape"},
        });
        assert!(serde_json::from_value::<RunInput>(body).is_err());
    }
}

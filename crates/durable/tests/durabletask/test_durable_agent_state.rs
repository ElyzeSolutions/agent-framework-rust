//! What the state keeps of a request, an answer and its token counts.
//!
//! Python writes version 1.1 here. This version writes only the shared version 2, so the old form is only read.
#![expect(
    clippy::module_inception,
    reason = "the Python class has the name of its file"
)]

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_durable::{DurableRunRequest, SessionState};
use serde_json::{Value, json};

use crate::retention::now;
use crate::state::map;

/// A state that got this request.
fn asked(request: &Value) -> SessionState {
    let request = DurableRunRequest::from_json(request.clone()).unwrap();
    let mut state = SessionState::new();
    let new = state.new_messages(&request).unwrap();
    state.add_request(&request, &new, now()).unwrap();
    state
}

/// The answer with these fields as an entry, and the state with it.
fn answered(fields: Value) -> (SessionState, Value) {
    let mut fields = map(fields);
    fields.entry("messages").or_insert_with(|| json!([]));
    let answer: AgentResponse = serde_json::from_value(fields.into()).unwrap();
    let mut state = SessionState::new();
    state.add_response("turn", &answer, now()).unwrap();
    let entry = Value::Object(state.entries().next().unwrap().json().clone());
    (state, entry)
}

mod test_durable_agent_state_request_orchestration_id {
    use serde_json::json;

    use super::asked;
    use crate::state::{empty, read};

    #[test]
    fn test_request_to_dict_includes_orchestration_id() {
        let state = asked(&json!({
            "message": "test", "correlationId": "corr-123", "orchestrationId": "orch-789",
        }));
        let entry = state.entries().next().unwrap();
        assert_eq!(entry.json()["orchestrationId"], "orch-789");
    }

    #[test]
    fn test_request_to_dict_excludes_orchestration_id_when_none() {
        let state = asked(&json!({"message": "test", "correlationId": "corr-123"}));
        let entry = state.entries().next().unwrap();
        assert!(!entry.json().contains_key("orchestrationId"));
    }

    #[test]
    fn test_request_from_dict_with_orchestration_id() {
        let mut raw = empty("2.0.0");
        raw["data"]["conversationHistory"] = json!([{
            "$type": "request", "correlationId": "corr-123", "createdAt": "2024-01-01T00:00:00Z",
            "messages": [{"role": "user", "contents": [{"$type": "text", "text": "test"}]}],
            "orchestrationId": "orch-from-dict",
        }]);
        let state = read(&raw);
        let entry = state.entries().next().unwrap();
        assert_eq!(entry.orchestration_id(), Some("orch-from-dict"));
    }

    #[test]
    fn test_request_from_run_request_with_orchestration_id() {
        let state = asked(&json!({
            "message": "test", "correlationId": "c", "orchestrationId": "orch-from-run-request",
        }));
        let entry = state.entries().next().unwrap();
        assert_eq!(entry.orchestration_id(), Some("orch-from-run-request"));
    }

    #[test]
    fn test_request_from_run_request_without_orchestration_id() {
        let state = asked(&json!({"message": "test", "correlationId": "c"}));
        assert_eq!(state.entries().next().unwrap().orchestration_id(), None);
    }
}

mod test_durable_agent_state_message_created_at {
    use chrono::{DateTime, Utc};
    use serde_json::json;

    use super::asked;
    use crate::retention::now;

    #[test]
    fn test_message_from_run_request_without_created_at_preserves_none() {
        let state = asked(&json!({"message": "test", "correlationId": "c"}));
        let entry = state.entries().next().unwrap();
        let at: DateTime<Utc> = entry.created_at().unwrap().parse().unwrap();
        assert_eq!(at, now());
    }

    #[test]
    fn test_message_from_run_request_with_created_at_parses_correctly() {
        let state = asked(&json!({
            "message": "test", "correlationId": "c", "created_at": "2024-01-15T10:30:00+00:00",
        }));
        let entry = state.entries().next().unwrap();
        let message = entry.stored_messages().next().unwrap();
        for at in [entry.created_at(), message.json()["createdAt"].as_str()] {
            let at: DateTime<Utc> = at.unwrap().parse().unwrap();
            let expected: DateTime<Utc> = "2024-01-15T10:30:00Z".parse().unwrap();
            assert_eq!(at, expected);
        }
    }
}

mod test_durable_agent_state {
    use agent_framework_durable::SavedState;
    use agent_framework_durable::state::EntryKind;
    use serde_json::{Value, json};

    use super::{answered, asked, restored};
    use crate::state::{empty, map, read};

    #[test]
    fn test_from_dict_deserialization() {
        let mut raw = empty("1.1.0");
        raw["data"]["conversationHistory"] = json!([{
            "$type": "request", "correlationId": "test-123", "createdAt": "2024-01-01T00:00:00Z",
            "messages": [{"role": "user", "contents": [{"$type": "text", "text": "Hello"}]}],
        }]);
        let state = SavedState::from_json(raw).unwrap();
        assert_eq!(state.schema_version(), "1.1.0");
        let SavedState::Legacy(state) = state else {
            panic!("this is an old version");
        };
        assert_eq!(state.message_count(), 1);
        assert_eq!(state.entries().next().unwrap().kind(), EntryKind::Request);
    }

    #[test]
    fn test_round_trip_serialization() {
        let state = asked(&json!({"message": "Test message", "correlationId": "test-456"}));
        let text = Value::Object(state.json().clone()).to_string();
        let cold = read(&serde_json::from_str(&text).unwrap());
        assert_eq!(cold, state);
        let entry = cold.entries().next().unwrap();
        assert_eq!(entry.correlation_id(), Some("test-456"));
        assert_eq!(entry.messages().unwrap()[0].text(), "Test message");
    }

    #[test]
    fn test_function_call_round_trip_preserves_string_arguments() {
        let call = json!({
            "type": "function_call", "call_id": "call-123", "name": "get_weather",
            "arguments": "{\"location\":\"Chicago\"}",
        });
        let (state, _) = answered(json!({"messages": [{"role": "assistant", "contents": [call]}]}));
        // Each byte stays, also the missing space.
        assert_eq!(restored(&state)["arguments"], call["arguments"]);
    }

    #[test]
    fn test_function_call_content_supports_legacy_mapping_arguments() {
        let mut raw = empty("2.0.0");
        raw["data"]["conversationHistory"] = json!([{"$type": "response", "messages": [{
            "role": "assistant",
            "contents": [{
                "$type": "functionCall", "callId": "call-123", "name": "get_weather",
                "arguments": {"location": "Chicago"},
            }],
        }]}]);
        let content = restored(&read(&raw));
        assert_eq!(content["type"], "function_call");
        assert_eq!(content["arguments"], json!({"location": "Chicago"}));
        assert_eq!(read(&raw).into_json(), map(raw));
    }
}

/// The first content of the state, for the framework.
fn restored(state: &SessionState) -> Value {
    let messages: Vec<Message> = state.entries().next().unwrap().messages().unwrap();
    json!(messages[0].contents[0])
}

mod test_durable_agent_state_usage {
    use serde_json::{Value, json};

    use super::answered;
    use crate::state::{empty, read};

    fn counts() -> Value {
        json!({"input_token_count": 150, "output_token_count": 250, "total_token_count": 400})
    }

    #[test]
    fn test_usage_to_dict() {
        let (_, entry) = answered(json!({"usage_details": counts()}));
        assert_eq!(
            entry["usage"],
            json!({"inputTokenCount": 150, "outputTokenCount": 250, "totalTokenCount": 400})
        );
    }

    #[test]
    fn test_usage_from_dict() {
        let mut raw = empty("2.0.0");
        raw["data"]["conversationHistory"] = json!([{"$type": "response", "usage": {
            "inputTokenCount": 100, "outputTokenCount": 200, "totalTokenCount": 300,
            "extensionData": {"extra": 7},
        }}]);
        let state = read(&raw);
        let usage = state.entries().next().unwrap().usage().unwrap().unwrap();
        let expected = json!({
            "input_token_count": 100, "output_token_count": 200, "total_token_count": 300, "extra": 7,
        });
        assert_eq!(json!(usage), expected);
    }

    #[test]
    fn test_usage_from_usage_details_with_extension_fields() {
        let mut usage = counts();
        usage["prompt_tokens"] = json!(100);
        usage["completion_tokens"] = json!(200);
        let (_, entry) = answered(json!({"usage_details": usage}));
        assert_eq!(
            entry["usage"]["extensionData"],
            json!({"prompt_tokens": 100, "completion_tokens": 200})
        );
    }

    #[test]
    fn test_usage_from_usage_none() {
        let (state, entry) = answered(json!({}));
        assert_eq!(entry.get("usage"), None);
        assert_eq!(state.entries().next().unwrap().usage().unwrap(), None);
    }

    #[test]
    fn test_usage_round_trip() {
        let mut usage = counts();
        usage["prompt_tokens"] = json!(50);
        for usage in [counts(), usage] {
            let (state, _) = answered(json!({"usage_details": usage}));
            let restored = state.entries().next().unwrap().usage().unwrap();
            assert_eq!(json!(restored.unwrap()), usage);
        }
    }
}

mod test_durable_agent_state_unknown_content {
    use serde_json::{Value, json};

    use super::{answered, restored};
    use crate::state::{empty, read};

    fn mcp_call() -> Value {
        json!({
            "type": "mcp_server_tool_call", "call_id": "call-1", "tool_name": "fetch",
            "server_name": "learn-mcp", "arguments": {"url": "https://example.com"},
        })
    }

    #[test]
    fn test_unknown_content_from_content_object_produces_serializable_dict() {
        let (_, entry) =
            answered(json!({"messages": [{"role": "assistant", "contents": [mcp_call()]}]}));
        let content = &entry["messages"][0]["contents"][0];
        assert_eq!(content["$type"], "unknown");
        assert_eq!(content["content"]["type"], "mcp_server_tool_call");
    }

    #[test]
    fn test_unknown_content_round_trip_preserves_content() {
        let (state, _) =
            answered(json!({"messages": [{"role": "assistant", "contents": [mcp_call()]}]}));
        let cold = read(&Value::Object(state.into_json()));
        let content = restored(&cold);
        for (name, value) in mcp_call().as_object().unwrap() {
            assert_eq!(&content[name], value);
        }
    }

    #[test]
    fn test_unknown_content_to_ai_content_fallback_on_invalid_type_dict() {
        let foreign = json!({"type": "bogus_not_a_real_content_type", "extra": "stuff"});
        let mut raw = empty("2.0.0");
        raw["data"]["conversationHistory"] = json!([{"$type": "response", "messages": [{
            "role": "assistant", "contents": [{"$type": "unknown", "content": foreign}],
        }]}]);
        let content = restored(&read(&raw));
        assert_eq!(content["type"], "unknown");
        assert_eq!(
            content["additional_properties"],
            json!({"content": foreign})
        );
    }
}

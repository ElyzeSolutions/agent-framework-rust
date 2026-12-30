//! The objects for answers and updates: fields, text and JSON.

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content, FinishReason,
    Message, Role,
};
use serde_json::{Value, json};

fn hello() -> Message {
    Message::user("Hello")
}

fn test_content() -> Content {
    Content::text("Test content")
}

#[test]
fn test_chat_response() {
    let response = ChatResponse::from(Message::assistant("I'm doing well, thank you!"));
    assert_eq!(response.messages[0].role, "assistant");
    assert_eq!(response.messages[0].text(), "I'm doing well, thank you!");
    assert_eq!(response.to_string(), response.text());
}

#[test]
fn test_chat_response_accepts_model_alias() {
    let response = ChatResponse {
        model: Some("claude-test".to_owned()),
        ..ChatResponse::from(Message::assistant("Hello"))
    };
    let written = serde_json::to_value(&response).unwrap();
    assert_eq!(written["model"], "claude-test");
    assert_eq!(
        serde_json::from_value::<ChatResponse>(written).unwrap(),
        response
    );
}

#[test]
fn test_chat_response_update() {
    let update = ChatResponseUpdate::new(vec![Content::text("I'm doing well, thank you!")]);
    assert_eq!(
        update.contents[0].as_text(),
        Some("I'm doing well, thank you!")
    );
    assert_eq!(update.contents[0].type_name(), "text");
    assert_eq!(update.text(), "I'm doing well, thank you!");
}

#[test]
fn test_chat_response_update_accepts_model_alias() {
    let update = ChatResponseUpdate {
        model: Some("claude-test".to_owned()),
        ..ChatResponseUpdate::new(vec![Content::text("Hello")])
    };
    let written = serde_json::to_value(&update).unwrap();
    assert_eq!(written["model"], "claude-test");
    assert_eq!(
        serde_json::from_value::<ChatResponseUpdate>(written).unwrap(),
        update
    );
}

#[test]
fn test_agent_run_response_init_single_message() {
    assert_eq!(AgentResponse::from(hello()).messages, [hello()]);
}

#[test]
fn test_agent_run_response_init_list_messages() {
    let response = AgentResponse::new(vec![hello(), hello()]);
    assert_eq!(response.messages.len(), 2);
    assert_eq!(response.messages[0], hello());
}

#[test]
fn test_agent_run_response_init_none_messages() {
    assert_eq!(AgentResponse::default().messages, []);
}

#[test]
fn test_agent_run_response_text_property() {
    assert_eq!(
        AgentResponse::new(vec![hello(), hello()]).text(),
        "Hello\nHello"
    );
}

#[test]
fn test_agent_run_response_text_separates_messages_around_tool_calls() {
    let call = Content::function_call("c1", "get_weather", "");
    let response = AgentResponse::new(vec![
        Message::new(Role::ASSISTANT, vec![Content::text("Let me check."), call]),
        Message::tool(vec![Content::function_result("c1", "sunny")]),
        Message::assistant("It is sunny."),
    ]);
    assert_eq!(response.text(), "Let me check.\nIt is sunny.");
}

#[test]
fn test_agent_run_response_text_property_empty() {
    assert_eq!(AgentResponse::default().text(), "");
}

#[test]
fn test_agent_run_response_str_method() {
    assert_eq!(AgentResponse::from(hello()).to_string(), "Hello");
}

#[test]
fn test_agent_run_response_update_init_content_list() {
    let update = AgentResponseUpdate::new(vec![test_content(), test_content()]);
    assert_eq!(update.contents.len(), 2);
    assert_eq!(update.contents[0], test_content());
}

#[test]
fn test_agent_run_response_update_init_none_content() {
    assert_eq!(AgentResponseUpdate::default().contents, []);
}

#[test]
fn test_agent_run_response_update_text_property() {
    let update = AgentResponseUpdate::new(vec![test_content(), test_content()]);
    assert_eq!(update.text(), "Test contentTest content");
}

#[test]
fn test_agent_run_response_update_text_property_empty() {
    assert_eq!(AgentResponseUpdate::default().text(), "");
}

#[test]
fn test_agent_run_response_update_str_method() {
    assert_eq!(
        AgentResponseUpdate::new(vec![test_content()]).to_string(),
        "Test content"
    );
}

#[test]
fn test_agent_run_response_update_created_at() {
    // The text of the provider stays as it is, with its digits and its time zone.
    for time in ["2024-12-01T00:31:30.000000Z", "2026-12-30T23:59:59.123456Z"] {
        let update = AgentResponseUpdate {
            created_at: Some(time.to_owned()),
            ..AgentResponseUpdate::text_part("test")
        };
        let written = serde_json::to_value(&update).unwrap();
        assert_eq!(written["created_at"], time);
        assert_eq!(
            serde_json::from_value::<AgentResponseUpdate>(written).unwrap(),
            update
        );
    }
}

#[test]
fn test_agent_run_response_created_at() {
    for time in ["2024-12-01T00:31:30.000000Z", "2026-12-30T23:59:59.123456Z"] {
        let response = AgentResponse {
            created_at: Some(time.to_owned()),
            ..AgentResponse::from(Message::assistant("Hello"))
        };
        let written = serde_json::to_value(&response).unwrap();
        assert_eq!(written["created_at"], time);
        assert_eq!(
            serde_json::from_value::<AgentResponse>(written).unwrap(),
            response
        );
    }
}

#[test]
fn test_chat_response_roundtrip_preserves_compaction_annotation_dict() {
    let group = json!({
        "id": "group_3", "kind": "assistant_text", "index": 3, "has_reasoning": true, "token_count": 15,
    });
    let message = Message::assistant("Hello").with_property("_group", group.clone());
    let written = serde_json::to_string(&ChatResponse::from(message)).unwrap();
    let restored: ChatResponse = serde_json::from_str(&written).unwrap();
    assert_eq!(restored.messages[0].additional_properties["_group"], group);
}

/// The JSON of a saved answer, with a name in the usage that is not a count.
fn saved_answer(answer: &str) -> Value {
    json!({
        "messages": [
            {"role": "user", "contents": [{"type": "text", "text": "Hello"}]},
            {"role": "assistant", "contents": [{"type": "text", "text": answer}]},
        ],
        "usage_details": {
            "type": "usage_details",
            "input_token_count": 5,
            "output_token_count": 8,
            "total_token_count": 13,
        },
    })
}

#[test]
fn test_chat_response_complex_serialization() {
    let mut saved = saved_answer("Hi there");
    saved["finish_reason"] = json!("stop");
    saved["model"] = json!("gpt-4");
    let response: ChatResponse = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(response.messages.len(), 2);
    assert_eq!(response.finish_reason, Some(FinishReason::STOP));
    assert_eq!(
        response
            .usage_details
            .as_ref()
            .unwrap()
            .get("total_token_count"),
        Some(13)
    );
    assert_eq!(response.model.as_deref(), Some("gpt-4"));

    let written = serde_json::to_value(&response).unwrap();
    assert_eq!(written["messages"].as_array().unwrap().len(), 2);
    assert!(written["messages"][0].is_object());
    assert_eq!(written["finish_reason"], "stop");
    assert_eq!(written["usage_details"], saved["usage_details"]);
    assert_eq!(written["model"], "gpt-4");
}

#[test]
fn test_agent_run_response_complex_serialization() {
    let saved = saved_answer("Hi");
    let response: AgentResponse = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(response.messages.len(), 2);
    assert_eq!(
        response
            .usage_details
            .as_ref()
            .unwrap()
            .get("input_token_count"),
        Some(5)
    );

    let written = serde_json::to_value(&response).unwrap();
    assert_eq!(written["messages"].as_array().unwrap().len(), 2);
    assert!(written["messages"][0].is_object());
    assert_eq!(written["usage_details"], saved["usage_details"]);
}

const ALL_TYPES: [&str; 12] = [
    "text",
    "data",
    "uri",
    "error",
    "function_call",
    "function_result",
    "usage",
    "hosted_file",
    "hosted_vector_store",
    "function_approval_request",
    "function_approval_response",
    "text_reasoning",
];

fn update_with_all_types() -> Value {
    let call =
        json!({"type": "function_call", "call_id": "call1", "name": "func", "arguments": {}});
    json!({"contents": [
        {"type": "text", "text": "Hello"},
        {"type": "data", "uri": "data:text/plain;base64,YmFzZTY0ZGF0YQ==", "media_type": "text/plain"},
        {"type": "uri", "uri": "http://example.com", "media_type": "text/html"},
        {"type": "error", "message": "An error occurred"},
        call,
        {"type": "function_result", "call_id": "call1", "result": "success"},
        {"type": "usage", "usage_details": {"input_token_count": 1}},
        {"type": "hosted_file", "file_id": "file123"},
        {"type": "hosted_vector_store", "vector_store_id": "vs123"},
        {"type": "function_approval_request", "id": "req1", "function_call": call},
        {"type": "function_approval_response", "id": "resp1", "approved": true, "function_call": call},
        {"type": "text_reasoning", "text": "reasoning"},
    ]})
}

#[test]
fn test_chat_response_update_all_content_types() {
    let update: ChatResponseUpdate = serde_json::from_value(update_with_all_types()).unwrap();
    let types: Vec<_> = update.contents.iter().map(Content::type_name).collect();
    assert_eq!(types, ALL_TYPES);
}

#[test]
fn test_agent_run_response_update_all_content_types() {
    for role in ["assistant", "user"] {
        let mut saved = update_with_all_types();
        saved["role"] = json!(role);
        let update: AgentResponseUpdate = serde_json::from_value(saved).unwrap();
        let types: Vec<_> = update.contents.iter().map(Content::type_name).collect();
        assert_eq!(types, ALL_TYPES);
        assert_eq!(update.role.as_ref().map(Role::as_str), Some(role));

        let written = serde_json::to_value(&update).unwrap();
        assert_eq!(written["contents"].as_array().unwrap().len(), 12);
        assert_eq!(written["role"], role);
    }
}

#[test]
fn test_agent_response_init_with_finish_reason() {
    let response = AgentResponse {
        finish_reason: Some("stop".into()),
        ..AgentResponse::from(Message::assistant("test"))
    };
    assert_eq!(response.finish_reason, Some(FinishReason::STOP));
}

#[test]
fn test_agent_response_update_init_with_finish_reason() {
    let update = AgentResponseUpdate {
        finish_reason: Some("stop".into()),
        ..AgentResponseUpdate::text_part("test")
    };
    assert_eq!(update.finish_reason, Some(FinishReason::STOP));
}

#[test]
fn test_agent_response_serialization_includes_finish_reason() {
    let response = AgentResponse {
        response_id: Some("test_123".to_owned()),
        finish_reason: Some(FinishReason::STOP),
        ..AgentResponse::from(Message::assistant("test"))
    };
    assert_eq!(
        serde_json::to_value(response).unwrap()["finish_reason"],
        "stop"
    );
}

#[test]
fn test_agent_response_update_serialization_includes_finish_reason() {
    let update = AgentResponseUpdate {
        response_id: Some("test_456".to_owned()),
        finish_reason: Some(FinishReason::TOOL_CALLS),
        ..AgentResponseUpdate::text_part("test")
    };
    assert_eq!(
        serde_json::to_value(update).unwrap()["finish_reason"],
        "tool_calls"
    );
}

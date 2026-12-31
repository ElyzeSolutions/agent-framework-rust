use agent_framework_types::{AgentResponse, Message, Raw, Role, UsageDetails};
use serde_json::json;

use crate::{DATE, map, token};

#[test]
fn json_serialization_roundtrips() {
    let original = AgentResponse {
        agent_id: Some("agentId".into()),
        response_id: Some("id".into()),
        created_at: Some(DATE.into()),
        usage_details: Some(UsageDetails::new()),
        raw: Raw::new("raw"),
        additional_properties: map(json!({"key": "value"})),
        continuation_token: Some(token()),
        ..AgentResponse::from(Message::assistant("the message"))
    };
    let json = serde_json::to_string(&original).unwrap();
    let result: AgentResponse = serde_json::from_str(&json).unwrap();
    assert_eq!(result.messages[0].role, Role::ASSISTANT);
    assert_eq!(result.text(), "the message");
    assert_eq!(result.agent_id.as_deref(), Some("agentId"));
    assert_eq!(result.created_at.as_deref(), Some(DATE));
    assert_eq!(result.continuation_token, Some(token()));
    assert_eq!(result, original);
    // Only the value of the provider stays behind.
    assert!(result.raw.is_empty());
}

#[test]
fn to_agent_response_updates_with_additional_properties_only_produces_single_update() {
    let response = AgentResponse {
        additional_properties: map(json!({"key": "value"})),
        ..AgentResponse::default()
    };
    let updates = response.to_updates();
    assert_eq!(updates.len(), 1);
    let expected = Some(map(json!({"key": "value"})));
    assert_eq!(updates[0].additional_properties, expected);
    assert_eq!(updates[0].contents, []);
}

#[test]
fn to_agent_response_updates_with_usage_only_produces_single_update() {
    let usage = UsageDetails::new().with(UsageDetails::TOTAL, 100);
    let response = AgentResponse {
        usage_details: Some(usage.clone()),
        ..AgentResponse::default()
    };
    let updates = response.to_updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].contents.len(), 1);
    assert_eq!(updates[0].contents[0].as_usage(), Some(&usage));
}

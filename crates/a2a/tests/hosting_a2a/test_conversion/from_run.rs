//! From an answer to parts.

use agent_framework_a2a::a2a_from_run;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, FunctionResult};

use super::*;

#[test]
fn test_a2a_from_run_converts_final_response() {
    let mut text = Content::text("hello");
    text.additional_properties = serde_json::from_value(json!({"source": "agent"})).unwrap();
    let address = "https://example.com/image.png";
    let response = AgentResponse::new(vec![
        user(vec![Content::text("omit me")]),
        assistant(vec![
            text,
            Content::uri(address, Some("image/png")).unwrap(),
            Content::data(b"audio", "audio/wav"),
        ]),
    ]);
    let parts = a2a_from_run(&response, None).unwrap();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0].as_text(), Some("hello"));
    assert_eq!(metadata(&parts[0]), json!({"source": "agent"}));
    let expected = [
        Part::url(address).with_media_type("image/png"),
        Part::raw(b"audio".to_vec()).with_media_type("audio/wav"),
    ];
    assert_eq!(parts[1..], expected);
}

#[test]
fn test_a2a_from_run_converts_streaming_update() {
    let update = AgentResponseUpdate {
        role: Some(OwnRole::ASSISTANT),
        message_id: Some("message-1".to_owned()),
        ..AgentResponseUpdate::new(vec![Content::text("chunk")])
    };
    let parts = a2a_from_run(&update, None).unwrap();
    assert_eq!(parts, [Part::text("chunk")]);
}

#[test]
fn test_a2a_from_run_preserves_empty_text_part() {
    let answer = assistant(vec![Content::text("")]);
    assert_eq!(a2a_from_run(&answer, None).unwrap(), [Part::text("")]);
}

#[test]
fn test_a2a_from_run_omits_unsupported_content() {
    let mut result = FunctionResult::new("call-1", vec![Content::text("Error: Function failed.")]);
    result.exception = Some("test-token-value at /srv/private/tool.py".into());
    let answer = assistant(vec![
        Content::function_call("call-1", "get_weather", "{}"),
        result.into(),
        Content::text("hello"),
    ]);
    let parts = a2a_from_run(&answer, None).unwrap();
    assert_eq!(parts, [Part::text("hello")]);
    assert!(!json!(parts).to_string().contains("test-token-value"));
}

#[test]
fn test_a2a_from_run_omits_user_messages() {
    let response = AgentResponse::new(vec![user(vec![Content::text("omit me")])]);
    assert_eq!(a2a_from_run(&response, None).unwrap().len(), 0);
}

fn refusal(contents: Vec<Content>, modes: Option<&Modes>) -> String {
    let error = a2a_from_run(&assistant(contents), modes).unwrap_err();
    error.message().to_owned()
}

#[test]
fn test_a2a_from_run_validates_advertised_output_modes() {
    let address = "https://example.com/image.png";
    let image = Content::uri(address, Some("image/png")).unwrap();
    assert!(refusal(vec![image.clone()], Some(&modes(["text"]))).contains("image/png"));
    let parts = a2a_from_run(&assistant(vec![image]), Some(&modes(["image/*"]))).unwrap();
    assert_eq!(parts, [Part::url(address).with_media_type("image/png")]);
}

#[test]
fn test_a2a_from_run_parses_json_text_for_json_output_mode() {
    let modes = modes(["application/json"]);
    let answer = assistant(vec![Content::text(r#"{"answer":42}"#)]);
    let parts = a2a_from_run(&answer, Some(&modes)).unwrap();
    assert_eq!(parts, [Part::data(json!({"answer": 42}))]);
    let refused = refusal(vec![Content::text("not json")], Some(&modes));
    assert!(refused.contains("not valid JSON"), "{refused}");
}

#[test]
fn test_a2a_from_run_rejects_text_for_incompatible_output_mode() {
    let modes = modes(["application/octet-stream"]);
    let refused = refusal(vec![Content::text("hello")], Some(&modes));
    assert!(refused.contains("cannot be converted"), "{refused}");
}

fn data(uri: &str) -> Content {
    let mut content = Content::data(b"", "application/octet-stream");
    content.as_media_mut().unwrap().uri = uri.to_owned();
    content
}

#[test]
fn test_a2a_from_run_rejects_invalid_data_uri() {
    let refused = refusal(vec![data("not-a-data-uri")], None);
    assert!(refused.contains("base64 data URI"), "{refused}");
}

#[test]
fn test_a2a_from_run_rejects_invalid_base64_data() {
    let uri = "data:application/octet-stream;base64,not valid base64";
    let refused = refusal(vec![data(uri)], None);
    assert!(refused.contains("invalid base64"), "{refused}");
}

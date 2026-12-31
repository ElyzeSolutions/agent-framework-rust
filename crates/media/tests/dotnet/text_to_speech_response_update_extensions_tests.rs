use agent_framework_core::types::Content;
use agent_framework_media::speech::{TextToSpeechResponse, TextToSpeechUpdate};
use serde_json::json;

use crate::support::{map, sound, usage};

#[test]
fn to_text_to_speech_response_successfully_creates_response() {
    let update = |contents, properties| TextToSpeechUpdate {
        model: Some("model123".to_owned()),
        additional_properties: map(properties),
        ..TextToSpeechUpdate::new(contents)
    };
    let updates = [
        update(vec![sound(1)], json!({"a": "b"})),
        update(vec![sound(2)], json!({})),
        update(vec![sound(3)], json!({"c": "d"})),
        TextToSpeechUpdate {
            response_id: Some("someResponse".to_owned()),
            ..update(Vec::new(), json!({}))
        },
    ];
    let response = TextToSpeechResponse::from_updates(updates).unwrap();
    assert_eq!(response.response_id.as_deref(), Some("someResponse"));
    assert_eq!(response.model.as_deref(), Some("model123"));
    let properties = map(json!({"a": "b", "c": "d"}));
    assert_eq!(response.additional_properties, properties);
    assert_eq!(response.contents, [sound(1), sound(2), sound(3)]);
    assert_eq!(response.usage_details, None);
}

#[test]
fn to_text_to_speech_response_usage_content_extracted_from_contents() {
    let counts = |counts| TextToSpeechUpdate::new(vec![Content::usage(usage(counts))]);
    let updates = [
        TextToSpeechUpdate::new(vec![sound(1)]),
        counts(&[("total_token_count", 42)]),
        TextToSpeechUpdate::new(vec![sound(2)]),
        counts(&[("input_token_count", 12), ("total_token_count", 24)]),
    ];
    let response = TextToSpeechResponse::from_updates(updates).unwrap();
    let counts = usage(&[("input_token_count", 12), ("total_token_count", 66)]);
    assert_eq!(response.usage_details, Some(counts));
    assert_eq!(response.contents, [sound(1), sound(2)]);
}

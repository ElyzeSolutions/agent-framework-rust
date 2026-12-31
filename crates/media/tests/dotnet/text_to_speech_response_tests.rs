use agent_framework_core::types::Content;
use agent_framework_media::speech::{SpeechUpdateKind, TextToSpeechResponse};

use crate::support::{extra, round_trips, sound, usage};

fn response() -> TextToSpeechResponse {
    TextToSpeechResponse {
        contents: vec![sound(1)],
        response_id: Some("12345".to_owned()),
        model: Some("someModel".to_owned()),
        additional_properties: extra(),
        ..TextToSpeechResponse::default()
    }
}

#[test]
fn json_serialization_roundtrips() {
    round_trips(&TextToSpeechResponse::default());
    let mut response = response();
    response.usage_details = Some(usage(&[("input_token_count", 5)]));
    round_trips(&response);
}

#[test]
fn to_text_to_speech_response_updates_returns_expected_update() {
    for counts in [None, Some(usage(&[("input_token_count", 100)]))] {
        let mut response = response();
        response.usage_details.clone_from(&counts);
        let [update] = &response.to_updates()[..] else {
            panic!("one update");
        };
        assert_eq!(update.response_id.as_deref(), Some("12345"));
        assert_eq!(update.model.as_deref(), Some("someModel"));
        assert_eq!(update.kind, SpeechUpdateKind::UPDATED);
        assert_eq!(update.contents[0], sound(1));
        assert_eq!(update.additional_properties, extra());
        let last: Vec<_> = counts.into_iter().map(Content::usage).collect();
        assert_eq!(update.contents[1..], last);
    }
}

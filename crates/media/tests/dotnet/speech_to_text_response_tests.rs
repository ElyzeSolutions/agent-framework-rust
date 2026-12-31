use std::time::Duration;

use agent_framework_core::types::Content;
use agent_framework_media::speech::{SpeechToTextResponse, SpeechUpdateKind};

use crate::support::{extra, round_trips, usage};

fn response() -> SpeechToTextResponse {
    SpeechToTextResponse {
        contents: vec![
            Content::text("Hello, "),
            Content::data([1, 2, 3, 4], "image/png"),
            Content::text("world!"),
        ],
        start: Some(Duration::from_secs(1)),
        end: Some(Duration::from_secs(2)),
        response_id: Some("12345".to_owned()),
        model: Some("someModel".to_owned()),
        additional_properties: extra(),
        ..SpeechToTextResponse::default()
    }
}

#[test]
fn json_serialization_roundtrips() {
    round_trips(&SpeechToTextResponse::default());
    let mut response = response();
    response.usage_details = Some(usage(&[("input_token_count", 5)]));
    round_trips(&response);
}

#[test]
fn to_string_outputs_text() {
    let line = format!("This is a test.{}It's multiple lines.", '\n');
    assert_eq!(SpeechToTextResponse::new(line.clone()).text(), line);
}

#[test]
fn to_speech_to_text_response_updates_returns_expected_update() {
    for counts in [None, Some(usage(&[("input_token_count", 100)]))] {
        let mut response = response();
        response.usage_details.clone_from(&counts);
        let [update] = &response.to_updates()[..] else {
            panic!("one update");
        };
        assert_eq!(update.response_id.as_deref(), Some("12345"));
        assert_eq!(update.model.as_deref(), Some("someModel"));
        assert_eq!(update.kind, SpeechUpdateKind::UPDATED);
        assert_eq!(update.start, Some(Duration::from_secs(1)));
        assert_eq!(update.end, Some(Duration::from_secs(2)));
        assert_eq!(update.contents[..3], response.contents);
        assert_eq!(update.additional_properties, extra());
        let last: Vec<_> = counts.into_iter().map(Content::usage).collect();
        assert_eq!(update.contents[3..], last);
    }
}

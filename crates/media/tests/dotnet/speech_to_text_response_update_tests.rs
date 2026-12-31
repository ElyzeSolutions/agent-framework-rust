use std::time::Duration;

use agent_framework_core::types::Content;
use agent_framework_media::speech::SpeechToTextUpdate;

use crate::support::{extra, round_trips};

#[test]
fn text_get_uses_first_text_content() {
    let update = SpeechToTextUpdate {
        contents: vec![
            Content::data([1, 2, 3, 4], "application/octet-stream"),
            Content::text("text-1"),
            Content::text("text-2"),
            Content::hosted_file("file-1"),
        ],
        ..SpeechToTextUpdate::default()
    };
    assert_eq!(update.text(), "text-1text-2");
}

#[test]
fn json_serialization_roundtrips() {
    round_trips(&SpeechToTextUpdate::default());
    round_trips(&SpeechToTextUpdate {
        kind: "transcribed".into(),
        contents: vec![
            Content::text("text-1"),
            Content::data([1, 2, 3, 4], "audio/wav"),
        ],
        start: Some(Duration::from_millis(5000)),
        end: Some(Duration::from_millis(10_500)),
        response_id: Some("id123".to_owned()),
        model: Some("modelId".to_owned()),
        additional_properties: extra(),
        ..SpeechToTextUpdate::default()
    });
}

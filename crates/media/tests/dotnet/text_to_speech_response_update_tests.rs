use agent_framework_media::speech::TextToSpeechUpdate;

use crate::support::{extra, round_trips, sound};

#[test]
fn json_serialization_roundtrips() {
    round_trips(&TextToSpeechUpdate::default());
    round_trips(&TextToSpeechUpdate {
        kind: "transcribed".into(),
        contents: vec![sound(1)],
        response_id: Some("id123".to_owned()),
        model: Some("modelId".to_owned()),
        additional_properties: extra(),
        ..TextToSpeechUpdate::default()
    });
}

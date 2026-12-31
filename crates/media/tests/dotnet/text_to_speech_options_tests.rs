use agent_framework_media::speech::TextToSpeechOptions;

use crate::support::{extra, round_trips};

#[test]
fn json_serialization_roundtrips() {
    round_trips(&TextToSpeechOptions::default());
    round_trips(&TextToSpeechOptions {
        model: Some("modelId".to_owned()),
        voice: Some("alloy".to_owned()),
        language: Some("en-US".to_owned()),
        audio_format: Some("mp3".to_owned()),
        speed: Some(1.5),
        pitch: Some(0.8),
        volume: Some(0.9),
        extra: extra(),
    });
}

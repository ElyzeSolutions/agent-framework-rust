use agent_framework_media::speech::SpeechToTextOptions;

use crate::support::{extra, round_trips};

#[test]
fn json_serialization_roundtrips() {
    round_trips(&SpeechToTextOptions::default());
    round_trips(&SpeechToTextOptions {
        model: Some("modelId".to_owned()),
        speech_language: Some("en-US".to_owned()),
        speech_sample_rate: Some(44_100),
        text_language: Some("de".to_owned()),
        prompt: Some("Names: Ada".to_owned()),
        extra: extra(),
    });
}

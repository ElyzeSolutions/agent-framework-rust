use std::time::Duration;

use agent_framework_core::types::Content;
use agent_framework_media::speech::{SpeechToTextResponse, SpeechToTextUpdate};
use serde_json::json;

use crate::support::{map, usage};

fn at(text: &str, start: u64, end: u64) -> SpeechToTextUpdate {
    SpeechToTextUpdate {
        model: Some("model123".to_owned()),
        start: Some(Duration::from_secs(start)),
        end: Some(Duration::from_secs(end)),
        ..SpeechToTextUpdate::new(text)
    }
}

fn with(content: Content) -> SpeechToTextUpdate {
    SpeechToTextUpdate {
        contents: vec![content],
        ..SpeechToTextUpdate::default()
    }
}

#[test]
fn to_speech_to_text_response_successfully_creates_response() {
    let updates = [
        SpeechToTextUpdate {
            model: Some("model123".to_owned()),
            additional_properties: map(json!({"a": "b"})),
            ..SpeechToTextUpdate::new("Hello ")
        },
        at("human, ", 10, 20),
        at("How ", 22, 23),
        at("are ", 23, 24),
        SpeechToTextUpdate {
            additional_properties: map(json!({"c": "d"})),
            ..at("You?", 24, 25)
        },
        SpeechToTextUpdate {
            contents: Vec::new(),
            response_id: Some("someResponse".to_owned()),
            ..at("", 25, 35)
        },
    ];
    let response = SpeechToTextResponse::from_updates(updates).unwrap();
    assert_eq!(response.response_id.as_deref(), Some("someResponse"));
    assert_eq!(response.start, Some(Duration::from_secs(10)));
    assert_eq!(response.end, Some(Duration::from_secs(35)));
    assert_eq!(response.model.as_deref(), Some("model123"));
    let properties = map(json!({"a": "b", "c": "d"}));
    assert_eq!(response.additional_properties, properties);
    assert_eq!(response.text(), "Hello human, How are You?");
    assert_eq!(response.usage_details, None);
}

#[test]
fn to_speech_to_text_response_coalescing_various_sequence_and_gap_lengths() {
    let image = || with(Content::data(b"hello", "image/png"));
    for sequences in 1..=3 {
        for length in 1..=3 {
            for gap in 1..=3 {
                for around in [false, true] {
                    let gaps = || (0..gap).map(|_| image());
                    let mut updates: Vec<_> = gaps().filter(|_| around).collect();
                    let mut expected = Vec::new();
                    for sequence in 0..sequences {
                        if sequence > 0 {
                            updates.extend(gaps());
                        }
                        let texts = (0..length).map(|part| format!("{sequence}-{part} "));
                        let texts: Vec<_> = texts.collect();
                        updates.extend(texts.iter().cloned().map(SpeechToTextUpdate::new));
                        expected.push(texts.concat());
                    }
                    updates.extend(gaps().filter(|_| around));

                    let response = SpeechToTextResponse::from_updates(updates).unwrap();
                    let borders = if around { sequences + 1 } else { sequences - 1 };
                    assert_eq!(response.contents.len(), sequences + borders * gap);
                    let texts = response.contents.iter().filter_map(Content::as_text);
                    assert_eq!(texts.collect::<Vec<_>>(), expected);
                }
            }
        }
    }
}

#[test]
fn to_speech_to_text_response_usage_content_extracted_from_contents() {
    let updates = [
        SpeechToTextUpdate::new("Hello, "),
        with(Content::usage(usage(&[("total_token_count", 42)]))),
        SpeechToTextUpdate::new("world!"),
        with(Content::usage(usage(&[
            ("input_token_count", 12),
            ("total_token_count", 24),
        ]))),
    ];
    let response = SpeechToTextResponse::from_updates(updates).unwrap();
    let counts = usage(&[("input_token_count", 12), ("total_token_count", 66)]);
    assert_eq!(response.usage_details, Some(counts));
    assert_eq!(response.contents, [Content::text("Hello, world!")]);
}

use agent_framework_core::{Tool, ToolChoice};
use agent_framework_media::realtime::{
    AudioFormat, RealtimeOptions, SessionKind, TranscriptionOptions, VoiceDetection,
};
use serde_json::json;

#[test]
fn constructor_parameterless_props_defaulted() {
    let options = RealtimeOptions::default();
    assert_eq!(options.kind, SessionKind::CONVERSATION);
    assert!(options.model.is_none());
    assert!(options.input_format.is_none());
    assert!(options.transcription.is_none());
    assert!(options.output_format.is_none());
    assert!(options.voice.is_none());
    assert!(options.instructions.is_none());
    assert!(options.max_output_tokens.is_none());
    assert_eq!(options.output_modalities.len(), 0);
    assert!(options.tool_choice.is_none());
    assert!(options.tools.is_none());
    assert!(options.voice_detection.is_none());
}

fn transcription() -> TranscriptionOptions {
    TranscriptionOptions {
        language: Some("en".to_owned()),
        model: Some("whisper-1".to_owned()),
        prompt: Some("greeting".to_owned()),
    }
}

#[test]
fn properties_roundtrip() {
    let tool = Tool::declaration("answer", "", json!({"type": "object"}));
    let mut options = RealtimeOptions {
        kind: SessionKind::TRANSCRIPTION,
        model: Some("gpt-4-realtime".to_owned()),
        input_format: Some(AudioFormat::new("audio/pcm", 16000)),
        output_format: Some(AudioFormat::new("audio/pcm", 24000)),
        transcription: Some(transcription()),
        voice: Some("alloy".to_owned()),
        instructions: Some("Be helpful".to_owned()),
        max_output_tokens: Some(500),
        output_modalities: vec!["text".to_owned(), "audio".to_owned()],
        tool_choice: Some(ToolChoice::AUTO),
        tools: Some(vec![tool.clone()]),
        ..RealtimeOptions::default()
    };
    // A change of a session keeps what it does not name.
    options.update(&RealtimeOptions {
        kind: SessionKind::TRANSCRIPTION,
        voice: Some("marin".to_owned()),
        ..RealtimeOptions::default()
    });
    assert_eq!(options.kind.as_str(), "transcription");
    assert_eq!(options.model.as_deref(), Some("gpt-4-realtime"));
    assert_eq!(options.input_format.unwrap().sample_rate, 16000);
    assert_eq!(options.output_format.unwrap().sample_rate, 24000);
    assert_eq!(options.transcription, Some(transcription()));
    assert_eq!(options.voice.as_deref(), Some("marin"));
    assert_eq!(options.instructions.as_deref(), Some("Be helpful"));
    assert_eq!(options.max_output_tokens, Some(500));
    assert_eq!(options.output_modalities, ["text", "audio"]);
    assert_eq!(options.tool_choice, Some(ToolChoice::AUTO));
    assert!(options.tools.unwrap()[0].is_same(&tool));
}

#[test]
fn transcription_options_properties_roundtrip() {
    let mut options = transcription();
    options.language = Some("fr".to_owned());
    options.model = Some("whisper-2".to_owned());
    options.prompt = None;
    let expected = TranscriptionOptions {
        language: Some("fr".to_owned()),
        model: Some("whisper-2".to_owned()),
        prompt: None,
    };
    assert_eq!(options, expected);
}

#[test]
fn transcription_options_prompt_defaults_to_null() {
    let options = TranscriptionOptions {
        prompt: None,
        ..transcription()
    };
    assert_eq!(options.prompt, TranscriptionOptions::default().prompt);
}

#[test]
fn voice_activity_detection_defaults_to_null() {
    assert_eq!(RealtimeOptions::default().voice_detection, None);
}

#[test]
fn voice_activity_detection_roundtrip() {
    let options = RealtimeOptions {
        voice_detection: Some(VoiceDetection::default()),
        ..RealtimeOptions::default()
    };
    assert_eq!(options.voice_detection, Some(VoiceDetection::default()));
}

#[test]
fn voice_activity_detection_options_default_values() {
    let detection = VoiceDetection::default();
    assert!(detection.is_enabled);
    assert!(detection.allows_interruption);
}

#[test]
fn voice_activity_detection_options_properties_roundtrip() {
    let mut detection = VoiceDetection {
        is_enabled: false,
        allows_interruption: false,
    };
    assert_ne!(detection, VoiceDetection::default());
    detection.is_enabled = true;
    detection.allows_interruption = true;
    assert_eq!(detection, VoiceDetection::default());
}

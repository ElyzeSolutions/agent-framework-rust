use agent_framework_media::realtime::AudioFormat;

#[test]
fn constructor_sets_properties() {
    let format = AudioFormat::new("audio/pcm", 16000);
    assert_eq!(format.media_type, "audio/pcm");
    assert_eq!(format.sample_rate, 16000);
}

#[test]
fn properties_roundtrip() {
    let mut format = AudioFormat::new("audio/pcm", 16000);
    format.media_type = "audio/wav".to_owned();
    format.sample_rate = 24000;
    assert_eq!(format, AudioFormat::new("audio/wav", 24000));
}

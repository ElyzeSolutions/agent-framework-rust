use agent_framework_media::speech::SpeechUpdateKind;

use crate::support::round_trips;

#[test]
fn constructor_value_roundtrips() {
    assert_eq!(SpeechUpdateKind::from("abc").as_str(), "abc");
    assert_eq!(SpeechUpdateKind::from("abc".to_owned()).to_string(), "abc");
}

#[test]
fn singletons_use_known_values() {
    for (kind, name) in [
        (SpeechUpdateKind::SESSION_OPEN, "session_open"),
        (SpeechUpdateKind::ERROR, "error"),
        (SpeechUpdateKind::UPDATING, "updating"),
        (SpeechUpdateKind::UPDATED, "updated"),
        (SpeechUpdateKind::SESSION_CLOSE, "session_close"),
    ] {
        assert_eq!(kind.as_str(), name);
        assert_eq!(kind, SpeechUpdateKind::from(name));
    }
}

#[test]
fn json_serialization_roundtrips() {
    let kind = SpeechUpdateKind::from("abc");
    round_trips(&kind);
    assert_eq!(serde_json::to_string(&kind).unwrap(), "\"abc\"");
}

use agent_framework_core::Session;

#[test]
fn deserialize_with_invalid_json_throws() {
    for text in ["42", "[]", "null", r#""session""#, "true"] {
        serde_json::from_str::<Session>(text).unwrap_err();
    }
}

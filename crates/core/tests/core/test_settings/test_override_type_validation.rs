use agent_framework_core::Secret;

use super::support::from_variables;

#[test]
fn test_valid_types_accepted() {
    let settings = from_variables("TEST_", []);
    assert_eq!(settings.get("timeout", Some(42)).unwrap(), Some(42));
    assert_eq!(settings.get("enabled", Some(true)).unwrap(), Some(true));
}

#[test]
fn test_str_accepted_for_secretstring() {
    let settings = from_variables("TEST_", []);
    let key = settings.get::<Secret>("api_key", Some("plain-string".into()));
    assert_eq!(key.unwrap().unwrap(), "plain-string");
}

#[test]
fn test_str_accepted_for_required_secretstring() {
    let settings = from_variables("", []);
    let key = settings.required::<Secret>("api_key", Some("my-secret".into()));
    assert_eq!(key.unwrap().expose(), "my-secret");
}

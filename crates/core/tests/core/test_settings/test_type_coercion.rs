use agent_framework_core::SettingValue;

use super::support::{EnvFile, Mode, assert_invalid, from_variables};

#[derive(Debug, PartialEq)]
struct Attempts(u8);

impl SettingValue for Attempts {
    fn read(text: &str) -> Option<Self> {
        let number = text.parse().ok();
        number.filter(|number| (1..=4).contains(number)).map(Self)
    }
}

#[test]
fn test_int_coercion() {
    let settings = from_variables("TEST_APP_", [("TEST_APP_TIMEOUT", "42")]);
    assert_eq!(settings.get("timeout", None).unwrap(), Some(42));
}

#[test]
fn test_float_coercion() {
    let settings = from_variables("TEST_APP_", [("TEST_APP_RATE_LIMIT", "2.5")]);
    assert_eq!(settings.get("rate_limit", None).unwrap(), Some(2.5));
}

#[test]
fn test_bool_coercion_true_values() {
    for text in ["true", "True", "TRUE", "1", "yes", "on"] {
        let settings = from_variables("TEST_APP_", [("TEST_APP_ENABLED", text)]);
        assert_eq!(settings.get("enabled", None).unwrap(), Some(true), "{text}");
    }
}

#[test]
fn test_bool_coercion_false_values() {
    for text in ["false", "False", "FALSE", "0", "no", "off"] {
        let settings = from_variables("TEST_APP_", [("TEST_APP_ENABLED", text)]);
        assert_eq!(
            settings.get("enabled", None).unwrap(),
            Some(false),
            "{text}"
        );
    }
}

#[test]
fn test_bool_coercion_ignores_surrounding_whitespace() {
    let settings = from_variables("TEST_APP_", [("TEST_APP_ENABLED", "  YeS  ")]);
    assert_eq!(settings.get("enabled", None).unwrap(), Some(true));
}

#[test]
fn test_invalid_optional_numeric_from_environment_raises() {
    let invalid = "sk-invalid-number";
    let settings = from_variables("TEST_APP_", [("TEST_APP_TIMEOUT", invalid)]);
    let error = settings.get::<i64>("timeout", None).unwrap_err();
    assert_invalid(
        &error,
        "timeout",
        "environment variable 'TEST_APP_TIMEOUT'",
        invalid,
    );

    let invalid = "not-a-float";
    let settings = from_variables("TEST_APP_", [("TEST_APP_RATE_LIMIT", invalid)]);
    let error = settings.get::<f64>("rate_limit", None).unwrap_err();
    let place = "environment variable 'TEST_APP_RATE_LIMIT'";
    assert_invalid(&error, "rate_limit", place, invalid);
}

#[test]
fn test_invalid_bool_from_environment_raises() {
    for invalid in ["maybe", "2", ""] {
        let settings = from_variables("TEST_APP_", [("TEST_APP_ENABLED", invalid)]);
        let error = settings.get::<bool>("enabled", None).unwrap_err();
        // "2" is no secret, and it can be a part of another text.
        assert_invalid(
            &error,
            "enabled",
            "environment variable 'TEST_APP_ENABLED'",
            "maybe",
        );
    }
}

#[test]
fn test_string_arm_preserves_provider_specific_parsing() {
    let json = r#"{"enabled": true}"#;
    let settings = from_variables("MIXED_", [("MIXED_TELEMETRY", json)]);
    let text: Option<String> = settings.get("telemetry", None).unwrap();
    assert_eq!(text.as_deref(), Some(json));
}

#[test]
fn test_literal_union_accepts_valid_and_rejects_invalid_environment_values() {
    let settings = from_variables("TEST_", [("TEST_MODE", "fast")]);
    assert_eq!(settings.get("mode", None).unwrap(), Some(Mode::Fast));
    let settings = from_variables("TEST_", [("TEST_MODE", "unknown")]);
    let error = settings.get::<Mode>("mode", None).unwrap_err();
    assert_invalid(
        &error,
        "mode",
        "environment variable 'TEST_MODE'",
        "unknown",
    );
    assert_eq!(Mode::read("safe"), Some(Mode::Safe));
}

#[test]
fn test_non_string_literal_union_coerces_environment_values() {
    let settings = from_variables("TEST_", [("TEST_ATTEMPTS", "2"), ("TEST_ENABLED", "false")]);
    assert_eq!(settings.get("attempts", None).unwrap(), Some(Attempts(2)));
    assert_eq!(settings.get("enabled", None).unwrap(), Some(false));
}

#[test]
fn test_non_string_literal_union_coerces_dotenv_values() {
    let file = EnvFile::new("TEST_ATTEMPTS=4\n");
    let settings = from_variables("TEST_", []);
    let settings = settings.with_env_file(file.path()).unwrap();
    assert_eq!(settings.get("attempts", None).unwrap(), Some(Attempts(4)));
}

#[test]
fn test_non_string_literal_uses_strict_type_equality() {
    let settings = from_variables("TEST_", [("TEST_VALUE", "true")]);
    let error = settings.get::<Attempts>("value", None).unwrap_err();
    assert_invalid(&error, "value", "environment variable 'TEST_VALUE'", "true");
}

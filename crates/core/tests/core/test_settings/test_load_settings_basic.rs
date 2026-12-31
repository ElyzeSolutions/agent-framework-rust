use super::support::{EnvFile, Number, assert_invalid, from_variables};

#[test]
fn test_non_optional_union_coercion() {
    for (raw, expected) in [("5", Number::Whole(5)), ("2.5", Number::Point(2.5))] {
        let settings = from_variables("UNION_", [("UNION_VALUE", raw)]);
        assert_eq!(settings.get("value", None).unwrap(), Some(expected));
        let file = EnvFile::new(&format!("UNION_VALUE={raw}\n"));
        let settings = from_variables("UNION_", []);
        let settings = settings.with_env_file(file.path()).unwrap();
        assert_eq!(settings.get("value", None).unwrap(), Some(expected));
    }
}

#[test]
fn test_invalid_non_optional_union_reports_source() {
    let invalid = "private-invalid-value";
    let settings = from_variables("UNION_", [("UNION_VALUE", invalid)]);
    let error = settings.get::<Number>("value", None).unwrap_err();
    assert_invalid(
        &error,
        "value",
        "environment variable 'UNION_VALUE'",
        invalid,
    );

    let file = EnvFile::new(&format!("UNION_VALUE={invalid}\n"));
    let settings = from_variables("UNION_", []);
    let settings = settings.with_env_file(file.path()).unwrap();
    let error = settings.get::<Number>("value", None).unwrap_err();
    let place = format!(".env file '{}'", file.path().display());
    assert_invalid(&error, "value", &place, invalid);
}

#[test]
fn test_fields_are_none_when_unset() {
    let settings = from_variables("TEST_APP_", []);
    assert_eq!(settings.get::<String>("api_key", None).unwrap(), None);
    assert_eq!(settings.get::<i64>("timeout", None).unwrap(), None);
    assert_eq!(settings.get::<bool>("enabled", None).unwrap(), None);
    assert_eq!(settings.get::<f64>("rate_limit", None).unwrap(), None);
}

#[test]
fn test_overrides() {
    let settings = from_variables("TEST_APP_", []);
    assert_eq!(settings.get("timeout", Some(60)).unwrap(), Some(60));
    assert_eq!(settings.get("enabled", Some(false)).unwrap(), Some(false));
}

#[test]
fn test_none_overrides_are_filtered() {
    let settings = from_variables("TEST_APP_", [("TEST_APP_TIMEOUT", "120")]);
    assert_eq!(settings.get("timeout", None).unwrap(), Some(120));
}

#[test]
fn test_env_vars() {
    let variables = [
        ("TEST_APP_API_KEY", "test-key-123"),
        ("TEST_APP_TIMEOUT", "120"),
        ("TEST_APP_ENABLED", "false"),
    ];
    let settings = from_variables("TEST_APP_", variables);
    let key: Option<String> = settings.get("api_key", None).unwrap();
    assert_eq!(key.as_deref(), Some("test-key-123"));
    assert_eq!(settings.get("timeout", None).unwrap(), Some(120));
    assert_eq!(settings.get("enabled", None).unwrap(), Some(false));
}

#[test]
fn test_overrides_beat_env_vars() {
    let settings = from_variables("TEST_APP_", [("TEST_APP_TIMEOUT", "120")]);
    assert_eq!(settings.get("timeout", Some(60)).unwrap(), Some(60));
}

#[test]
fn test_no_prefix() {
    let settings = from_variables("", [("API_KEY", "no-prefix-key")]);
    let key: Option<String> = settings.get("api_key", None).unwrap();
    assert_eq!(key.as_deref(), Some("no-prefix-key"));
}

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{SettingValue, Settings};

use super::support::{EnvFile, assert_invalid, from_variables};

fn with_file<const N: usize>(file: &EnvFile, variables: [(&str, &str); N]) -> Settings {
    let settings = from_variables("TEST_APP_", variables);
    settings.with_env_file(file.path()).unwrap()
}

#[test]
fn test_load_from_dotenv() {
    let file = EnvFile::new("TEST_APP_API_KEY=dotenv-key\nTEST_APP_TIMEOUT=90\n");
    let settings = with_file(&file, []);
    let key: Option<String> = settings.get("api_key", None).unwrap();
    assert_eq!(key.as_deref(), Some("dotenv-key"));
    assert_eq!(settings.get("timeout", None).unwrap(), Some(90));
}

#[test]
fn test_dotenv_overrides_env_vars_when_env_file_path_is_set() {
    let file = EnvFile::new("TEST_APP_API_KEY=dotenv-key\n");
    let settings = with_file(&file, [("TEST_APP_API_KEY", "real-env-key")]);
    let key: Option<String> = settings.get("api_key", None).unwrap();
    assert_eq!(key.as_deref(), Some("dotenv-key"));
}

#[test]
fn test_env_vars_are_used_when_env_file_path_is_not_set() {
    let settings = from_variables("TEST_APP_", [("TEST_APP_API_KEY", "real-env-key")]);
    let key: Option<String> = settings.get("api_key", None).unwrap();
    assert_eq!(key.as_deref(), Some("real-env-key"));
}

#[test]
fn test_overrides_beat_dotenv_and_env_vars() {
    let file = EnvFile::new("TEST_APP_TIMEOUT=90\n");
    let settings = with_file(&file, [("TEST_APP_TIMEOUT", "120")]);
    assert_eq!(settings.get("timeout", Some(60)).unwrap(), Some(60));
}

#[test]
fn test_override_ignores_invalid_lower_priority_values() {
    let file = EnvFile::new("TEST_APP_TIMEOUT=invalid\n");
    let settings = with_file(&file, [("TEST_APP_TIMEOUT", "also-invalid")]);
    assert_eq!(settings.get("timeout", Some(60)).unwrap(), Some(60));
}

#[test]
fn test_invalid_dotenv_value_raises_without_falling_back_to_environment() {
    fn check<T: SettingValue + std::fmt::Debug>(field: &str, invalid: &str, valid: &str) {
        let variable = format!("TEST_APP_{}", field.to_uppercase());
        let file = EnvFile::new(&format!("{variable}={invalid}\n"));
        let settings = with_file(&file, [(&variable, valid)]);
        let error = settings.get::<T>(field, None).unwrap_err();
        let place = format!(".env file '{}'", file.path().display());
        assert_invalid(&error, field, &place, invalid);
    }
    check::<i64>("timeout", "not-an-int", "30");
    check::<f64>("rate_limit", "not-a-float", "2.5");
    check::<bool>("enabled", "maybe", "true");
}

#[test]
fn test_bool_and_float_from_dotenv() {
    let file = EnvFile::new("TEST_APP_ENABLED=ON\nTEST_APP_RATE_LIMIT=2.5\n");
    let settings = with_file(&file, []);
    assert_eq!(settings.get("enabled", None).unwrap(), Some(true));
    assert_eq!(settings.get("rate_limit", None).unwrap(), Some(2.5));
}

#[test]
fn test_missing_dotenv_file_raises() {
    let error = Settings::new("TEST_APP_").with_env_file("/nonexistent/.env");
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("/nonexistent/.env"));
}

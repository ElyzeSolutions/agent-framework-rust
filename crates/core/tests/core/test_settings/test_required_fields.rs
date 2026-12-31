use agent_framework_core::types::ErrorKind;

use super::support::from_variables;

#[test]
fn test_required_field_provided() {
    let settings = from_variables("TEST_", []);
    let name = settings.required("name", Some("my-app".to_owned()));
    assert_eq!(name.unwrap(), "my-app");
    assert_eq!(
        settings.get::<String>("optional_field", None).unwrap(),
        None
    );
}

#[test]
fn test_required_field_from_env() {
    let settings = from_variables("TEST_", [("TEST_NAME", "env-app")]);
    assert_eq!(
        settings.required::<String>("name", None).unwrap(),
        "env-app"
    );
}

#[test]
fn test_required_field_missing_raises() {
    let settings = from_variables("TEST_", []);
    let error = settings.required::<String>("name", None).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    let expected = "Required setting 'name' was not provided. Set it via the 'name' parameter or the 'TEST_NAME' \
                    environment variable.";
    assert_eq!(error.message(), expected);
}

#[test]
fn test_without_required_fields_param_allows_none() {
    let settings = from_variables("TEST_", []);
    assert_eq!(settings.get::<String>("name", None).unwrap(), None);
}

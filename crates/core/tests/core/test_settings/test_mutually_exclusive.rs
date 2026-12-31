use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_core::{Settings, exactly_one};

use super::support::from_variables;

/// Two settings of which a client needs exactly one.
#[derive(Debug, PartialEq, Default)]
struct Sources {
    a: Option<String>,
    b: Option<String>,
}

fn load(settings: &Settings, a: Option<&str>, b: Option<&str>) -> Result<Sources> {
    let found = Sources {
        a: settings.get("source_a", a.map(str::to_owned))?,
        b: settings.get("source_b", b.map(str::to_owned))?,
    };
    exactly_one(&[
        ("source_a", found.a.is_some()),
        ("source_b", found.b.is_some()),
    ])?;
    Ok(found)
}

#[test]
fn test_exactly_one_set_passes() {
    let found = load(&from_variables("TEST_", []), Some("value-a"), None).unwrap();
    assert_eq!((found.a.as_deref(), found.b), (Some("value-a"), None));
}

#[test]
fn test_none_set_raises() {
    let error = load(&from_variables("TEST_", []), None, None).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    let expected = "Exactly one of 'source_a', 'source_b' must be provided, but none was set.";
    assert_eq!(error.message(), expected);
}

#[test]
fn test_both_set_raises() {
    let error = load(&from_variables("TEST_", []), Some("a"), Some("b")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    let expected = "Only one of 'source_a', 'source_b' may be provided, but multiple were set: 'source_a', 'source_b'.";
    assert_eq!(error.message(), expected);
}

#[test]
fn test_env_var_counts_as_set() {
    let settings = from_variables("TEST_", [("TEST_SOURCE_B", "env-b")]);
    let found = load(&settings, None, None).unwrap();
    assert_eq!(found.b.as_deref(), Some("env-b"));
}

#[test]
fn test_env_var_and_override_both_set_raises() {
    let settings = from_variables("TEST_", [("TEST_SOURCE_B", "env-b")]);
    let error = load(&settings, Some("a"), None).unwrap_err();
    assert!(error.message().contains("multiple were set"));
}

#[test]
fn test_mixed_required_and_exclusive() {
    let settings = from_variables("TEST_", []);
    let other = settings.required("other", Some("required-val".to_owned()));
    assert_eq!(other.unwrap(), "required-val");
    let found = load(&settings, None, Some("b")).unwrap();
    assert_eq!((found.a, found.b.as_deref()), (None, Some("b")));
}

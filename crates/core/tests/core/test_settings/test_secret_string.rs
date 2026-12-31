use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

use agent_framework_core::Secret;
use agent_framework_core::types::{Error, ErrorKind};

use super::support::{EnvFile, from_variables};

const MASK: &str = "**********";

#[test]
fn test_secretstring_from_env() {
    let settings = from_variables("SECRET_", [("SECRET_API_KEY", "secret-value")]);
    let key: Secret = settings.get("api_key", None).unwrap().unwrap();
    assert_eq!(key, "secret-value");
}

#[test]
fn test_secretstring_from_override() {
    let settings = from_variables("SECRET_", []);
    let given = Some("kwarg-secret".into());
    let key: Secret = settings.get("api_key", given).unwrap().unwrap();
    assert_eq!(key, "kwarg-secret");
}

#[test]
fn test_secretstring_from_wrapped_override() {
    let settings = from_variables("SECRET_", []);
    let given = Secret::from("my-secret");
    let key = settings.get("api_key", Some(given)).unwrap().unwrap();
    assert_eq!(key.expose(), "my-secret");
}

#[test]
fn test_secretstring_from_dotenv() {
    let file = EnvFile::new("SECRET_API_KEY=my-secret\n");
    let settings = from_variables("SECRET_", []);
    let settings = settings.with_env_file(file.path()).unwrap();
    let key: Secret = settings.get("api_key", None).unwrap().unwrap();
    assert_eq!(key.expose(), "my-secret");
    assert_eq!(key.to_string(), MASK);
    // Nobody can print the file or the variables either.
    let settings = settings.with_prefix("");
    assert!(!format!("{settings:?}").contains("my-secret"));
}

#[test]
fn test_secretstring_masked_in_repr() {
    let shown = format!("{:?}", Secret::from("my-secret"));
    assert_eq!(shown, format!("Secret({MASK})"));
}

#[test]
fn test_secretstring_masked_in_string_conversion() {
    for value in ["my-secret", "", "x", "secret\nwith\tcontrols"] {
        let secret = Secret::from(value);
        assert_eq!(secret.to_string(), MASK);
        assert_eq!(format!("{secret}"), MASK);
    }
}

#[test]
fn test_secretstring_format_spec_applies_to_mask() {
    let secret = Secret::from("my-secret");
    assert_eq!(format!("{secret:>20}"), format!("{MASK:>20}"));
    assert_eq!(format!("{secret:*^20}"), format!("{MASK:*^20}"));
    assert_eq!(format!("{secret:.3}"), format!("{MASK:.3}"));
    assert_eq!(format!("{secret:20.3}"), format!("{MASK:20.3}"));
}

#[test]
fn test_secretstring_masked_in_containers() {
    let secret = Secret::from("my-secret");
    assert_eq!(format!("{:?}", [&secret]), format!("[Secret({MASK})]"));
    let map = HashMap::from([(secret, "value")]);
    assert_eq!(format!("{map:?}"), format!("{{Secret({MASK}): \"value\"}}"));
}

#[test]
fn test_secretstring_masked_in_exception() {
    let secret = Secret::from("my-secret");
    let error = Error::new(ErrorKind::InvalidValue, format!("Invalid key: {secret}"));
    assert_eq!(error.message(), format!("Invalid key: {MASK}"));
    assert!(!format!("{error:?}").contains("my-secret"));
}

#[test]
fn test_secretstring_value_semantics() {
    for value in ["my-secret", ""] {
        let secret = Secret::from(value);
        assert_eq!(secret.len(), value.len());
        assert_eq!(secret.is_empty(), value.is_empty());
        assert_eq!(secret, Secret::from(value));
        assert_eq!(secret, value);
        assert_ne!(secret, Secret::from("another-secret"));
        assert_ne!(secret, "another-secret");
        let hasher = std::collections::hash_map::RandomState::new();
        assert_eq!(hasher.hash_one(&secret), hasher.hash_one(value));
        assert_eq!(HashSet::from([secret, Secret::from(value)]).len(), 1);
    }
}

#[test]
fn test_get_secret_value_compat() {
    let secret = Secret::from("my-secret");
    assert_eq!(format!("Bearer {}", secret.expose()), "Bearer my-secret");
}

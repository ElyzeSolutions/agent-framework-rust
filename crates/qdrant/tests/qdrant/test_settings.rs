//! `test_settings.py`: the address and the key.
//!
//! A test gives its own variables. Changing the variables of the process would disturb the tests beside it.

use std::path::PathBuf;

use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_qdrant::{QdrantSettings, QdrantStore};
use agent_framework_types::ErrorKind;
use serde_json::json;

use crate::support::{definition, open, result};
use agent_framework_vectors::Collection;
use agent_framework_vectors::testing::FakeService;

fn environment() -> Settings {
    let variables = Environment::empty()
        .with("QDRANT_URL", "https://environment.example")
        .with("QDRANT_API_KEY", "environment-key");
    Settings::new("QDRANT_").with_environment(variables)
}

/// A file that goes away at the end of the test.
struct File(PathBuf);

impl File {
    fn new(bytes: &[u8]) -> Self {
        let path = std::env::temp_dir().join(format!("{}.env", uuid::Uuid::new_v4()));
        std::fs::write(&path, bytes).unwrap();
        Self(path)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.0));
    }
}

const BOTH: &str = "QDRANT_URL=https://file.example\nQDRANT_API_KEY=file-key\n";

/// The settings are good for a store and for its collections.
fn check(settings: &QdrantSettings, url: &str, key: &str) {
    assert_eq!(settings.url.as_deref(), Some(url));
    assert_eq!(settings.api_key.as_ref().map(Secret::expose), Some(key));
    let store = QdrantStore::connect(settings).unwrap();
    Collection::<agent_framework_types::JsonMap>::open(&store, "test", definition()).unwrap();
}

#[test]
fn test_settings_wrap_environment_secrets() {
    let settings = QdrantSettings::new().or_from(&environment()).unwrap();
    check(&settings, "https://environment.example", "environment-key");
    assert!(!format!("{settings:?}").contains("environment-key"));
    let store = QdrantStore::connect(&settings).unwrap();
    assert!(!format!("{store:?}").contains("environment-key"));
}

#[test]
fn test_constructor_uses_environment_settings() {
    let settings = QdrantSettings::new().or_from(&environment()).unwrap();
    check(&settings, "https://environment.example", "environment-key");
}

#[test]
fn test_explicit_env_file_overrides_environment() {
    let utf_16: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(BOTH.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    for bytes in [BOTH.as_bytes(), &utf_16] {
        let file = File::new(bytes);
        let settings = environment().with_env_file(&file.0).unwrap();
        let settings = QdrantSettings::new().or_from(&settings).unwrap();
        check(&settings, "https://file.example", "file-key");
    }
}

#[test]
fn test_explicit_settings_override_file_and_environment() {
    let file = File::new(BOTH.as_bytes());
    for key in ["explicit-key", ""] {
        let given = QdrantSettings::new()
            .url("https://explicit.example")
            .api_key(key);
        let settings = environment().with_env_file(&file.0).unwrap();
        let settings = given.or_from(&settings).unwrap();
        check(&settings, "https://explicit.example", key);
    }
}

#[test]
fn test_none_overrides_allow_partial_file_and_environment_settings() {
    let file = File::new(b"QDRANT_URL=https://file.example\n");
    let settings = environment().with_env_file(&file.0).unwrap();
    let settings = QdrantSettings::new().or_from(&settings).unwrap();
    check(&settings, "https://file.example", "environment-key");
}

#[test]
fn test_absent_settings_keep_sdk_defaults_without_implicit_dotenv() {
    let settings = Settings::new("QDRANT_").with_environment(Environment::empty());
    let settings = QdrantSettings::new().or_from(&settings).unwrap();
    assert_eq!(settings, QdrantSettings::new());
    QdrantStore::connect(&settings).unwrap();
}

#[test]
fn test_missing_env_file_fails_before_sdk_creation() {
    let path = std::env::temp_dir().join("not-there-7d1a.env");
    let error = environment().with_env_file(path).unwrap_err();
    assert!(error.to_string().contains("not-there-7d1a.env"), "{error}");
}

/// The compiler refuses a wrong type. A wrong value fails here, and no request leaves.
#[test]
fn test_invalid_settings_fail_before_sdk_creation() {
    for settings in [
        QdrantSettings::new().url(""),
        QdrantSettings::new().url("not-a-url"),
        QdrantSettings::new().api_key("a\nb"),
    ] {
        let error = QdrantStore::connect(&settings).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(!format!("{error:?}").contains("a\\nb"));
    }
}

#[tokio::test]
async fn test_store_collection_reuses_injected_client() {
    let service = FakeService::new(|_| result(json!({ "exists": true })));
    let table = open(&service, "documents", definition()).unwrap();
    assert_eq!(table.name(), "documents");
    assert_eq!(table.definition().fields().len(), 8);
    assert!(table.exists().await.unwrap());
    assert_eq!(service.seen()[0].line(), "GET collections/documents/exists");
}

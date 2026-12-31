//! The address, the key and the names.
//!
//! A test gives its own variables. Changing the variables of the process would disturb the tests beside it.

use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_cosmos::{CosmosSettings, CosmosStore};
use agent_framework_vectors::{Collection, Definition};

use crate::support::Fake;
use crate::support::vectors::{Table, definition, open, store};

const ENDPOINT: &str = "https://account.documents.azure.com/";
const FILE: &str = "AZURE_COSMOS_ENDPOINT=https://file.documents.azure.com/\n\
    AZURE_COSMOS_DATABASE_NAME=file-db\n\
    AZURE_COSMOS_CONTAINER_NAME=file-container\n\
    AZURE_COSMOS_KEY=ZmlsZS1rZXk=\n";

fn variables(all: &[(&str, &str)]) -> Settings {
    let environment = all.iter().fold(Environment::empty(), |all, (name, value)| {
        all.with(format!("AZURE_COSMOS_{name}"), *value)
    });
    Settings::new("AZURE_COSMOS_").with_environment(environment)
}

/// A file that goes away at the end of the test.
struct File(PathBuf);

impl File {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("{}.env", uuid::Uuid::new_v4()));
        std::fs::write(&path, FILE).unwrap();
        Self(path)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.0));
    }
}

/// The definition without a name.
fn unnamed() -> Definition {
    Definition::new(definition().fields().iter().cloned()).unwrap()
}

#[test]
fn test_settings_precedence() {
    let file = File::new();
    let settings = variables(&[
        ("ENDPOINT", "https://process.documents.azure.com/"),
        ("DATABASE_NAME", "process-db"),
    ]);
    let settings = settings.with_env_file(&file.0).unwrap();
    let settings = CosmosSettings::new().endpoint(ENDPOINT).or_from(&settings);
    let settings = settings.unwrap();
    assert_eq!(settings.endpoint.as_deref(), Some(ENDPOINT));
    assert_eq!(settings.database_name.as_deref(), Some("file-db"));
    assert_eq!(settings.container_name.as_deref(), Some("file-container"));
    let key = settings.key.as_ref().map(Secret::expose);
    assert_eq!(key, Some("ZmlsZS1rZXk="));
}

#[test]
fn test_owned_store_uses_masked_key_and_closes_only_client() {
    let settings = CosmosSettings::new()
        .endpoint(ENDPOINT)
        .database_name("db")
        .key("c2VjcmV0");
    let store = CosmosStore::connect(&settings).unwrap();
    assert_eq!(store.database_name(), "db");
    let table = open(&store, definition()).unwrap();
    assert_eq!(table.name(), "items");
    for text in [format!("{settings:?}"), format!("{store:?}")] {
        assert!(!text.contains("c2VjcmV0"), "{text}");
    }
}

/// A connection in Rust closes by itself, so this test has only the settings.
#[test]
fn test_owned_clients_resolve_settings_and_close() {
    let file = File::new();
    let settings = variables(&[
        ("ENDPOINT", "https://env.documents.azure.com/"),
        ("KEY", "ZW52LWtleQ=="),
    ]);
    let settings = settings.with_env_file(&file.0).unwrap();
    let settings = CosmosSettings::new()
        .database_name("explicit-db")
        .or_from(&settings)
        .unwrap();
    let endpoint = settings.endpoint.as_deref();
    assert_eq!(endpoint, Some("https://file.documents.azure.com/"));
    assert_eq!(
        settings.key.as_ref().map(Secret::expose),
        Some("ZmlsZS1rZXk=")
    );
    let store = CosmosStore::connect(&settings).unwrap();
    assert_eq!(store.database_name(), "explicit-db");
    let table: Table =
        Collection::open(&store, settings.container_name.as_deref(), unnamed()).unwrap();
    assert_eq!(table.name(), "file-container");
}

#[tokio::test]
async fn test_injected_clients_bypass_settings_and_remain_open() {
    let fake = Fake::new();
    let client = fake.client();
    let store = CosmosStore::new(Arc::clone(&client), "db1").unwrap();
    let table = open(&store, definition()).unwrap();
    assert!(!table.exists().await.unwrap());
    drop((table, store));
    client.check_database("db1").await.unwrap();
}

#[test]
fn test_injected_account_resolves_database_independently() {
    let settings = variables(&[("DATABASE_NAME", "env-db")]);
    for (given, expected) in [
        (CosmosSettings::new(), "env-db"),
        (
            CosmosSettings::new().database_name("explicit-db"),
            "explicit-db",
        ),
    ] {
        let name = given.or_from(&settings).unwrap().database_name.unwrap();
        let store = CosmosStore::new(Fake::new().client(), name).unwrap();
        assert_eq!(store.database_name(), expected);
    }
}

#[test]
fn test_injected_collection_resolves_container_independently() {
    let settings = variables(&[("CONTAINER_NAME", "env-container")]);
    let store = store(&Fake::new());
    for (given, expected) in [
        (CosmosSettings::new(), "env-container"),
        (
            CosmosSettings::new().container_name("explicit-container"),
            "explicit-container",
        ),
    ] {
        let settings = given.or_from(&settings).unwrap();
        let name = settings.container_name.as_deref();
        let table: Table = Collection::open(&store, name, unnamed()).unwrap();
        assert_eq!(table.name(), expected);
    }
}

/// The name of the definition counts. No variable changes it.
#[test]
fn test_injected_clients_use_registered_collection_name() {
    let fields = definition().fields().to_vec();
    let definition = Definition::new(fields).unwrap().named("registered-items");
    let table = open(&store(&Fake::new()), definition).unwrap();
    assert_eq!(table.name(), "registered-items");
    assert_eq!(
        table.definition().collection_name(),
        Some("registered-items")
    );
}

#[test]
fn test_injected_clients_report_missing_selector() {
    let settings = CosmosSettings::new().endpoint(ENDPOINT).key("a2V5");
    let error = CosmosStore::connect(&settings).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("AZURE_COSMOS_DATABASE_NAME"));
    let error = CosmosStore::new(Fake::new().client(), "").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let store = store(&Fake::new());
    let error = open(&store, unnamed()).map(drop).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("collection name"), "{error}");
}

/// The compiler checks the type of the credential.
#[test]
fn test_missing_settings_and_invalid_credential() {
    let full = || CosmosSettings::new().endpoint(ENDPOINT).database_name("db");
    let mut no_endpoint = full().key("a2V5");
    no_endpoint.endpoint = Some(String::new());
    for (settings, name) in [
        (CosmosSettings::new(), "AZURE_COSMOS_ENDPOINT"),
        (no_endpoint, "AZURE_COSMOS_ENDPOINT"),
        (full(), "AZURE_COSMOS_KEY"),
        (full().key(""), "AZURE_COSMOS_KEY"),
    ] {
        let settings = settings.or_from(&variables(&[])).unwrap();
        let error = CosmosStore::connect(&settings).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::SettingNotFound);
        assert!(error.message().contains(name), "{error}");
    }
    // A key is a text in base64.
    let error = CosmosStore::connect(&full().key("no key!")).unwrap_err();
    assert!(!error.to_string().contains("no key!"));
}

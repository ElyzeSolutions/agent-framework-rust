//! `test_settings.py`: the address, the database and the names.
//!
//! A test gives its own variables. Changing the variables of the process would disturb the tests beside it.

use std::time::Duration;

use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_documentdb::{DocumentDbSettings, DocumentDbStore};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::{Collection, Definition};
use tempfile::NamedTempFile;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

use crate::fixtures::{Table, definition};
use crate::support::Fake;

fn variables(all: &[(&str, &str)]) -> Settings {
    let environment = all.iter().fold(Environment::empty(), |all, (name, value)| {
        all.with(format!("AZURE_DOCUMENTDB_{name}"), *value)
    });
    Settings::new("AZURE_DOCUMENTDB_").with_environment(environment)
}

fn environment() -> Settings {
    variables(&[
        ("CONNECTION_STRING", "mongodb://environment"),
        ("DATABASE_NAME", "environment_db"),
    ])
}

/// A file that goes away at the end of the test.
fn file(bytes: &[u8]) -> NamedTempFile {
    let file = NamedTempFile::new().unwrap();
    std::fs::write(file.path(), bytes).unwrap();
    file
}

const FILE: &str = "AZURE_DOCUMENTDB_CONNECTION_STRING=mongodb://file\n\
    AZURE_DOCUMENTDB_DATABASE_NAME=file_db\n";

fn address(settings: &DocumentDbSettings) -> Option<&str> {
    settings.connection_string.as_ref().map(Secret::expose)
}

fn unnamed() -> Definition {
    Definition::new(definition().fields().iter().cloned()).unwrap()
}

#[test]
fn test_public_settings_use_af_secret_string() {
    let settings = variables(&[
        ("CONNECTION_STRING", "mongodb://user:secret@example"),
        ("DATABASE_NAME", "environment_db"),
    ]);
    let settings = DocumentDbSettings::new().or_from(&settings).unwrap();
    assert_eq!(address(&settings), Some("mongodb://user:secret@example"));
    assert!(!format!("{settings:?}").contains("secret@"));
    assert_eq!(settings.database_name.as_deref(), Some("environment_db"));
}

/// The first byte of a connection with TLS is 22.
#[tokio::test]
async fn test_explicit_settings_precede_file_and_environment() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let file = file(FILE.as_bytes());
    let settings = environment().with_env_file(file.path()).unwrap();
    let settings = DocumentDbSettings::new()
        .connection_string(format!("mongodb://127.0.0.1:{port}/?retryWrites=true"))
        .database_name("explicit_db")
        .or_from(&settings)
        .unwrap();
    let store = DocumentDbStore::connect(&settings).await.unwrap();
    assert_eq!(store.database().name(), "explicit_db");
    let first = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        stream.read_u8().await.unwrap()
    };
    let first = tokio::time::timeout(Duration::from_secs(20), first).await;
    assert_eq!(first.unwrap(), 22);
}

#[test]
fn test_selected_file_precedes_environment_and_uses_encoding() {
    let utf_16 = FILE.encode_utf16().flat_map(u16::to_le_bytes);
    let utf_16: Vec<u8> = [0xff, 0xfe].into_iter().chain(utf_16).collect();
    let file = file(&utf_16);
    let settings = environment().with_env_file(file.path()).unwrap();
    let settings = DocumentDbSettings::new().or_from(&settings).unwrap();
    assert_eq!(address(&settings), Some("mongodb://file"));
    assert_eq!(settings.database_name.as_deref(), Some("file_db"));
}

#[tokio::test]
async fn test_missing_or_empty_settings_rejected_before_client() {
    let empty = DocumentDbSettings::new()
        .connection_string("")
        .database_name("db");
    for settings in [DocumentDbSettings::new(), empty] {
        let error = DocumentDbStore::connect(&settings).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::SettingNotFound);
        assert!(error.to_string().contains("connection_string"), "{error}");
    }
}

/// `retryWrites` is not an option here: the store always switches it off.
#[tokio::test]
async fn test_client_options_rejected() {
    let settings = || {
        DocumentDbSettings::new()
            .connection_string("mongodb://explicit")
            .database_name("db")
    };
    for settings in [
        settings().connection_string("mongodb://explicit/?tls=false"),
        settings().app_name(""),
        settings().app_name("x\0y"),
        settings().app_name("x".repeat(129)),
    ] {
        let error = DocumentDbStore::connect(&settings).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{settings:?}");
    }
}

#[tokio::test]
async fn test_injected_client_bypasses_settings_and_remains_caller_owned() {
    let fake = Fake::new().await;
    let client = fake.client().await;
    let settings = DocumentDbSettings::new().database_name("borrowed");
    let store = DocumentDbStore::with_client(&client, &settings).unwrap();
    assert_eq!(store.database().name(), "borrowed");
    drop(store);
    let names = client.database("borrowed").list_collection_names().await;
    assert_eq!(names.unwrap().len(), 0);
}

#[tokio::test]
async fn test_injected_database_and_collection_bypass_settings() {
    let fake = Fake::new().await;
    let database = fake.database().await;
    let store = DocumentDbStore::new(database.clone());
    let table: Table = Collection::open(&store, None, definition()).unwrap();
    assert!(!table.exists().await.unwrap());
    drop((table, store));
    assert_eq!(database.list_collection_names().await.unwrap().len(), 0);
}

#[tokio::test]
async fn test_injected_objects_ignore_connection_settings() {
    let fake = Fake::new().await;
    let client = fake.client().await;
    let settings = DocumentDbSettings::new()
        .connection_string("mongodb://ignored/?tls=false")
        .database_name("explicit_db")
        .collection_name("x".repeat(256));
    let store = DocumentDbStore::with_client(&client, &settings).unwrap();
    let table: Table = Collection::open(&store, Some("explicit_collection"), unnamed()).unwrap();
    assert!(!table.exists().await.unwrap());
    let command = fake.commands("listCollections").remove(0);
    assert_eq!(command.get_str("$db").unwrap(), "explicit_db");
}

#[tokio::test]
async fn test_injected_account_resolves_database_independently() {
    let client = Fake::new().await.client().await;
    let settings = variables(&[("DATABASE_NAME", "environment_db")]);
    let explicit = DocumentDbSettings::new().database_name("explicit_db");
    for (given, expected) in [
        (DocumentDbSettings::new(), "environment_db"),
        (explicit, "explicit_db"),
    ] {
        let settings = given.or_from(&settings).unwrap();
        let store = DocumentDbStore::with_client(&client, &settings).unwrap();
        assert_eq!(store.database().name(), expected);
    }
}

#[tokio::test]
async fn test_injected_collection_resolves_collection_independently() {
    let store = DocumentDbStore::new(Fake::new().await.database().await);
    let settings = variables(&[("COLLECTION_NAME", "environment_collection")]);
    let explicit = DocumentDbSettings::new().collection_name("explicit_collection");
    for (given, expected) in [
        (DocumentDbSettings::new(), "environment_collection"),
        (explicit, "explicit_collection"),
    ] {
        let settings = given.or_from(&settings).unwrap();
        let name = settings.collection_name.as_deref();
        let table: Table = Collection::open(&store, name, unnamed()).unwrap();
        assert_eq!(table.name(), expected);
    }
}

/// The name of the definition counts. No variable changes it.
#[tokio::test]
async fn test_injected_collection_uses_registered_definition_before_environment() {
    let store = DocumentDbStore::new(Fake::new().await.database().await);
    let definition = unnamed().named("registered_collection");
    let table: Table = Collection::open(&store, None, definition).unwrap();
    assert_eq!(table.name(), "registered_collection");
}

#[tokio::test]
async fn test_injected_objects_report_missing_selector() {
    let fake = Fake::new().await;
    let settings = DocumentDbSettings::new();
    let error = DocumentDbStore::with_client(&fake.client().await, &settings).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    let text = error.to_string();
    assert!(text.contains("AZURE_DOCUMENTDB_DATABASE_NAME"), "{text}");
    assert!(text.contains("database_name"), "{text}");
    let store = DocumentDbStore::new(fake.database().await);
    let table: Result<Table, _> = Collection::open(&store, None, unnamed());
    let error = table.map(drop).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("collection name"), "{error}");
}

#[tokio::test]
async fn test_store_children_reuse_resolved_client() {
    let fake = Fake::new().await;
    let store = DocumentDbStore::new(fake.database().await);
    assert_eq!(
        store
            .database()
            .list_collection_names()
            .await
            .unwrap()
            .len(),
        0
    );
    let connections = fake.greetings().len();
    let table: Table = Collection::open(&store, None, definition()).unwrap();
    assert!(!table.exists().await.unwrap());
    assert_eq!(fake.greetings().len(), connections);
}

//! `test_settings.py`: the address, the database and the name of the program.
//!
//! A test gives its own variables. Changing the variables of the process would disturb the tests beside it.

use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_mongodb::{MongoSettings, MongoStore};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::store::VectorStore;
use tempfile::NamedTempFile;

use crate::fixtures::{Table, definition};
use crate::support::Fake;

fn variables(all: &[(&str, &str)]) -> Settings {
    let environment = all.iter().fold(Environment::empty(), |all, (name, value)| {
        all.with(format!("MONGODB_{name}"), *value)
    });
    Settings::new("MONGODB_").with_environment(environment)
}

/// A file that goes away at the end of the test.
fn file(bytes: &[u8]) -> NamedTempFile {
    let file = NamedTempFile::new().unwrap();
    std::fs::write(file.path(), bytes).unwrap();
    file
}

/// The store and its collections reach this server, this database, and with this name.
async fn check(settings: &MongoSettings, fake: &Fake, database: &str, app: Option<&str>) {
    let store = MongoStore::connect(settings).await.unwrap();
    works(&store, fake, database).await;
    let greeting = fake.greetings().remove(0);
    let client = greeting.get_document("client").unwrap();
    let name = client.get_document("application").ok();
    let name = name.map(|application| application.get_str("name").unwrap());
    assert_eq!(name, app);
}

async fn works(store: &MongoStore, fake: &Fake, database: &str) {
    assert_eq!(store.database().name(), database);
    let table = Table::open(store, "test", definition()).unwrap();
    assert!(!table.exists().await.unwrap());
    let command = fake.commands("listCollections").pop().unwrap();
    assert_eq!(command.get_str("$db").unwrap(), database);
}

#[test]
fn test_settings_mask_uri() {
    let settings = variables(&[
        ("URI", "mongodb://user:password@example.test"),
        ("DATABASE_NAME", "vectors"),
    ]);
    let settings = MongoSettings::new().or_from(&settings).unwrap();
    let uri = settings.uri.as_ref().map(Secret::expose);
    assert_eq!(uri, Some("mongodb://user:password@example.test"));
    assert!(!format!("{settings:?}").contains("password"));
}

/// The connections close with the last store that uses them.
#[tokio::test]
async fn test_environment_settings_and_owned_close() {
    let fake = Fake::new().await;
    let settings = variables(&[
        ("URI", &fake.uri()),
        ("DATABASE_NAME", "environment_db"),
        ("APP_NAME", "environment-app"),
    ]);
    let settings = MongoSettings::new().or_from(&settings).unwrap();
    check(&settings, &fake, "environment_db", Some("environment-app")).await;
}

#[tokio::test]
async fn test_env_file_overrides_environment() {
    let fake = Fake::new().await;
    let text = format!(
        "MONGODB_URI={}\nMONGODB_DATABASE_NAME=file_db\nMONGODB_APP_NAME=file-app\n",
        fake.uri()
    );
    let utf_16 = text.encode_utf16().flat_map(u16::to_le_bytes);
    let utf_16: Vec<u8> = [0xff, 0xfe].into_iter().chain(utf_16).collect();
    let environment = variables(&[
        ("URI", "mongodb://environment.test"),
        ("DATABASE_NAME", "environment_db"),
    ]);
    for bytes in [text.as_bytes(), &utf_16] {
        let file = file(bytes);
        let settings = environment.clone().with_env_file(file.path()).unwrap();
        let settings = MongoSettings::new().or_from(&settings).unwrap();
        check(&settings, &fake, "file_db", Some("file-app")).await;
    }
}

#[tokio::test]
async fn test_explicit_settings_override_file_and_environment() {
    let fake = Fake::new().await;
    let file = file(b"MONGODB_URI=mongodb://file.test\nMONGODB_DATABASE_NAME=file_db\n");
    let environment = variables(&[
        ("URI", "mongodb://environment.test"),
        ("DATABASE_NAME", "environment_db"),
    ]);
    let settings = MongoSettings::new()
        .uri(fake.uri())
        .database_name("explicit_db")
        .app_name("explicit-app");
    let settings = settings.or_from(&environment.with_env_file(file.path()).unwrap());
    let settings = settings.unwrap();
    check(&settings, &fake, "explicit_db", Some("explicit-app")).await;
}

#[tokio::test]
async fn test_required_settings_fail_before_sdk_creation() {
    let new = MongoSettings::new;
    for (settings, missing) in [
        (new(), "MONGODB_URI"),
        (new().uri("mongodb://localhost"), "MONGODB_DATABASE_NAME"),
        (new().database_name("vectors"), "MONGODB_URI"),
        (new().uri("").database_name("vectors"), "MONGODB_URI"),
        (
            new().uri("mongodb://localhost").database_name(""),
            "MONGODB_DATABASE_NAME",
        ),
    ] {
        let error = MongoStore::connect(&settings).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::SettingNotFound);
        assert!(error.to_string().contains(missing), "{error}");
    }
}

#[tokio::test]
async fn test_injected_client_bypasses_settings_and_remains_borrowed() {
    let fake = Fake::new().await;
    let client = fake.client().await;
    let settings = MongoSettings::new().database_name("vectors");
    let store = MongoStore::with_client(&client, &settings).unwrap();
    works(&store, &fake, "vectors").await;
    drop(store);
    let names = client.database("vectors").list_collection_names().await;
    assert_eq!(names.unwrap().len(), 0);
}

#[tokio::test]
async fn test_injected_client_ignores_connection_settings() {
    let fake = Fake::new().await;
    let client = fake.client().await;
    let settings = MongoSettings::new().database_name("vectors");
    for settings in [
        settings.clone().uri("mongodb://unused"),
        settings.app_name("unused"),
    ] {
        let store = MongoStore::with_client(&client, &settings).unwrap();
        works(&store, &fake, "vectors").await;
    }
    let greetings = fake.greetings();
    let mut clients = greetings
        .iter()
        .filter_map(|it| it.get_document("client").ok());
    assert!(clients.all(|client| !client.contains_key("application")));
}

#[tokio::test]
async fn test_injected_client_database_name_precedence() {
    let fake = Fake::new().await;
    let client = fake.client().await;
    let environment = variables(&[
        ("URI", "not-a-mongodb-uri"),
        ("APP_NAME", ""),
        ("DATABASE_NAME", "environment_db"),
    ]);
    let explicit = MongoSettings::new().database_name("explicit_db");
    for (settings, expected) in [
        (MongoSettings::new(), "environment_db"),
        (explicit, "explicit_db"),
    ] {
        let settings = settings.or_from(&environment).unwrap();
        let store = MongoStore::with_client(&client, &settings).unwrap();
        works(&store, &fake, expected).await;
    }
}

#[tokio::test]
async fn test_injected_client_requires_database_name() {
    let fake = Fake::new().await;
    let store = MongoStore::with_client(&fake.client().await, &MongoSettings::new());
    let error = store.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.to_string().contains("database_name"), "{error}");
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_store_collections_reuse_resolved_client_without_settings() {
    let fake = Fake::new().await;
    let store = MongoStore::new(fake.database().await);
    let before = store.list_collections(&serde_json::Map::new()).await;
    assert_eq!(before.unwrap().len(), 0);
    let connections = fake.greetings().len();
    works(&store, &fake, "vectors").await;
    // One client asks how the server is, and it has one connection for commands. A second client would greet again.
    assert_eq!(fake.greetings().len(), connections);
}

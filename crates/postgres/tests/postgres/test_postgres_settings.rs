//! Where the address comes from. Each address is a port of this computer, so a test sees which one the store takes.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_postgres::{PostgresStore, PostgresStoreBuilder};
use agent_framework_sql::testing::{Event, FakeDatabase};
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::Collection;
use agent_framework_vectors::store::VectorStore;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::timeout;
use uuid::Uuid;

use crate::conftest::Shape;

const VARIABLE: &str = "POSTGRES_CONNECTION_STRING";

/// A port that takes connections and closes them.
struct Server(TcpListener);

impl Server {
    async fn new() -> Self {
        Self(TcpListener::bind("127.0.0.1:0").await.unwrap())
    }

    fn address(&self) -> String {
        let port = self.0.local_addr().unwrap().port();
        format!(
            "host=127.0.0.1 port={port} user=somebody password=private-test-value sslmode=disable"
        )
    }

    /// True when the store connects here.
    async fn is_asked_by(&self, store: &PostgresStore) -> bool {
        let options = JsonMap::new();
        let accept = async {
            let (mut stream, _) = timeout(Duration::from_secs(5), self.0.accept())
                .await
                .ok()?
                .ok()?;
            let mut start = [0; 8];
            stream.read_exact(&mut start).await.ok()?;
            stream.shutdown().await.ok()
        };
        let (accepted, listed) = tokio::join!(accept, store.list_collections(&options));
        let error = listed.unwrap_err();
        assert!(!format!("{error:?}").contains("private-test-value"));
        accepted.is_some()
    }
}

fn environment(address: &str) -> Environment {
    Environment::empty().with(VARIABLE, address)
}

/// A file that goes away at the end of the test.
struct EnvFile(PathBuf);

impl EnvFile {
    fn new(text: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{}.env", Uuid::new_v4()));
        std::fs::write(&path, text).unwrap();
        Self(path)
    }
}

impl Drop for EnvFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn failed(builder: PostgresStoreBuilder) -> agent_framework_types::Error {
    builder.build().err().unwrap()
}

#[test]
fn test_public_settings_use_af_secret_string() {
    let address = "host=environment password=private-test-value";
    let settings = Settings::new("POSTGRES_").with_environment(environment(address));
    let value: Secret = settings.required("connection_string", None).unwrap();
    assert_eq!(value.expose(), address);
    assert_eq!(value.to_string(), "**********");
    assert!(!format!("{settings:?} {value:?}").contains("private-test-value"));
}

#[tokio::test]
async fn test_explicit_connection_precedes_file_and_environment() {
    let server = Server::new().await;
    let file = EnvFile::new(&format!("{VARIABLE}='host=file password=file-secret'\n"));
    for address in [Secret::from(server.address()), server.address().into()] {
        let builder = PostgresStore::builder()
            .environment(environment("host=environment"))
            .env_file(&file.0)
            .connection_string(address);
        assert!(server.is_asked_by(&builder.build().unwrap()).await);
    }
}

/// The file is always UTF-8, as for each client of the framework.
#[tokio::test]
async fn test_selected_file_precedes_environment_and_uses_encoding() {
    let server = Server::new().await;
    let file = EnvFile::new(&format!("# é\n{VARIABLE}='{}'\n", server.address()));
    let builder = PostgresStore::builder()
        .environment(environment("host=environment"))
        .env_file(&file.0);
    assert!(server.is_asked_by(&builder.build().unwrap()).await);
}

#[tokio::test]
async fn test_environment_fallback_without_schema_override() {
    let server = Server::new().await;
    let file = EnvFile::new("POSTGRES_SCHEMA=also_ignored\n");
    let environment = environment(&server.address()).with("POSTGRES_SCHEMA", "must_not_be_used");
    let builder = PostgresStore::builder()
        .environment(environment)
        .env_file(&file.0);
    assert!(server.is_asked_by(&builder.build().unwrap()).await);
    // The schema comes only from the program.
    for (schema, expected) in [
        (None, "public"),
        (Some("explicit_schema"), "explicit_schema"),
    ] {
        let database = FakeDatabase::default();
        let mut builder = PostgresStore::builder().database(Arc::new(database.clone()));
        if let Some(schema) = schema {
            builder = builder.schema(schema);
        }
        let store = builder.build().unwrap();
        store.list_collections(&JsonMap::new()).await.unwrap();
        assert_eq!(database.last().values, [expected]);
    }
}

#[test]
fn test_no_implicit_dotenv_discovery_or_default_database() {
    let error = failed(PostgresStore::builder().environment(Environment::empty()));
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.to_string().contains(VARIABLE), "{error}");
}

#[test]
fn test_empty_explicit_connection_does_not_fall_back() {
    for address in ["", " \t\n", "   "] {
        let builder = PostgresStore::builder().environment(environment("host=environment"));
        let error = failed(builder.connection_string(address));
        assert!(error.to_string().contains("must not be empty"), "{error}");
    }
}

#[test]
fn test_empty_resolved_connection_does_not_fall_back() {
    let empty = failed(PostgresStore::builder().environment(environment("")));
    let file = EnvFile::new(&format!("{VARIABLE}=''\n"));
    let builder = PostgresStore::builder().environment(environment("host=environment"));
    for error in [empty, failed(builder.env_file(&file.0))] {
        assert!(error.to_string().contains("must not be empty"), "{error}");
    }
}

#[test]
fn test_selected_missing_file_is_not_ignored_with_explicit_connection() {
    let missing = std::env::temp_dir().join(format!("{}.env", Uuid::new_v4()));
    let builder = PostgresStore::builder().connection_string("host=explicit");
    assert_eq!(
        failed(builder.env_file(missing)).kind(),
        ErrorKind::SettingNotFound
    );
}

#[tokio::test]
async fn test_injected_client_bypasses_loader_and_remains_borrowed() {
    let database = FakeDatabase::default();
    let builder = PostgresStore::builder()
        .environment(environment("not valid; must not be read"))
        .database(Arc::new(database.clone()));
    builder.build().unwrap().close().await;
    assert!(!database.events().contains(&Event::Close));
}

#[tokio::test]
async fn test_injected_client_ignores_conflicting_settings_without_reading() {
    let missing = "/does/not/exist.env";
    let start = || PostgresStore::builder().environment(environment("not valid"));
    for builder in [
        start().connection_string("host=explicit"),
        start().connection_string(""),
        start().env_file(missing),
        start().env_file(""),
        start()
            .connection_string("invalid conninfo")
            .env_file(missing),
    ] {
        let database = FakeDatabase::default();
        let store = builder
            .schema("caller_schema")
            .database(Arc::new(database.clone()));
        let store = store.build().unwrap();
        store.list_collections(&JsonMap::new()).await.unwrap();
        assert_eq!(database.last().values, ["caller_schema"]);
        store.close().await;
        assert_eq!(database.events().len(), 1);
    }
}

#[tokio::test]
async fn test_store_children_reuse_resolved_client_without_loading_again() {
    let database = FakeDatabase::default();
    let store = PostgresStore::builder()
        .database(Arc::new(database.clone()))
        .build()
        .unwrap();
    let open = || Collection::<Value>::open(&store, None, Shape::default().definition()).unwrap();
    for _ in 0..2 {
        open().get(["one"]).await.unwrap();
    }
    assert_eq!(database.events().len(), 2);
    let child = open();
    store.close().await;
    assert!(child.get(["one"]).await.is_err());
}

/// The error of a wrong address never quotes it.
#[test]
fn a_wrong_address_stays_secret() {
    for address in [
        "host=a pasword=private-test-value",
        "postgresql://a:private-test-value@[b",
    ] {
        let error = failed(PostgresStore::builder().connection_string(address));
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(
            !format!("{error:?}").contains("private-test-value"),
            "{error:?}"
        );
    }
}

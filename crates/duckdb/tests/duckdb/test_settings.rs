use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_duckdb::{Config, Connection, DuckDbStoreBuilder};
use agent_framework_sql::testing::{Event, FakeDatabase};
use agent_framework_sql::{Row, Statement};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::VectorStore;

use crate::conftest::{Folder, open, small, start};

const VARIABLE: &str = "DUCKDB_CONNECTION_STRING";
const TOKEN: &str = "synthetic-not-a-real-token";

/// A database without tables.
struct Empty;

impl Connection for Empty {
    fn run(&mut self, _: &Statement) -> Result<Vec<Row>> {
        Ok(Vec::new())
    }
}

/// Each address and its options that the store has opened.
#[derive(Clone, Default)]
struct Opened(Arc<Mutex<Vec<(String, Config)>>>);

impl Opened {
    fn all(&self) -> Vec<(String, Config)> {
        self.0.lock().unwrap().clone()
    }

    fn with(&self, builder: DuckDbStoreBuilder) -> DuckDbStoreBuilder {
        let opened = self.clone();
        builder.opener(move |address, config| {
            let call = (address.expose().to_owned(), config.clone());
            opened.0.lock().unwrap().push(call);
            Ok(Box::new(Empty))
        })
    }
}

/// The address that this store opens.
async fn address_of(builder: DuckDbStoreBuilder) -> String {
    let opened = Opened::default();
    let store = opened.with(builder).build().unwrap();
    assert_eq!(opened.all(), []);
    store.list_collections(&JsonMap::new()).await.unwrap();
    let [(address, _)] = opened.all().try_into().unwrap();
    address
}

fn environment(address: &str) -> Environment {
    Environment::empty().with(VARIABLE, address)
}

fn env_file(folder: &Folder, text: impl AsRef<[u8]>) -> PathBuf {
    let path = folder.path("selected.env");
    std::fs::write(&path, text).unwrap();
    path
}

fn failed(builder: DuckDbStoreBuilder) -> Error {
    Opened::default().with(builder).build().err().unwrap()
}

fn is_empty_address(error: &Error) -> bool {
    error.kind() == ErrorKind::InvalidValue && error.to_string().contains("must not be empty")
}

#[test]
fn test_public_settings_keep_uri_masked() {
    let environment = environment("md:db?motherduck_token=private-test-token");
    let settings = Settings::new("DUCKDB_").with_environment(environment);
    let address: Secret = settings.required("connection_string", None).unwrap();
    assert!(address.expose().ends_with("private-test-token"));
    assert!(!address.to_string().contains("private-test-token"));
    assert!(!format!("{address:?} {settings:?}").contains("private-test-token"));
}

#[tokio::test]
async fn test_explicit_precedes_selected_file_and_environment() {
    let folder = Folder::new();
    let file = env_file(&folder, "DUCKDB_CONNECTION_STRING=file.duckdb\n");
    for value in ["explicit.duckdb".into(), Secret::from("explicit.duckdb")] {
        let builder = start().environment(environment("environment.duckdb"));
        let builder = builder.env_file(&file).connection_string(value);
        assert_eq!(address_of(builder).await, "explicit.duckdb");
    }
}

/// A file with another encoding than UTF-8 is an error, and never a reason to take the next place.
#[tokio::test]
async fn test_selected_file_precedes_environment_and_uses_encoding() {
    let folder = Folder::new();
    let text = "DUCKDB_CONNECTION_STRING=é.duckdb\n";
    let builder = || start().environment(environment("environment.duckdb"));
    let file = env_file(&folder, text);
    assert_eq!(address_of(builder().env_file(file)).await, "é.duckdb");
    let wide: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    failed(builder().env_file(env_file(&folder, wide)));
}

#[tokio::test]
async fn test_environment_precedes_persistent_default() {
    let builder = start().environment(environment("from-env.duckdb"));
    assert_eq!(address_of(builder).await, "from-env.duckdb");
    assert_eq!(address_of(start()).await, "agent-framework.duckdb");
}

#[tokio::test]
async fn test_dotenv_not_discovered_and_no_early_file_created() {
    let folder = Folder::new();
    let file = folder.path(".env");
    std::fs::write(file, "DUCKDB_CONNECTION_STRING=from-dotenv.duckdb\n").unwrap();
    let _entered = folder.enter();
    assert_eq!(address_of(start()).await, "agent-framework.duckdb");
    assert!(!folder.path("agent-framework.duckdb").exists());
}

#[test]
fn test_empty_explicit_uri_does_not_fall_back() {
    for value in ["", " \t ", "  "] {
        let builder = start().environment(environment("valid.duckdb"));
        assert!(is_empty_address(&failed(builder.connection_string(value))));
    }
}

#[test]
fn test_empty_selected_uri_does_not_fall_back() {
    let folder = Folder::new();
    let file = env_file(&folder, "DUCKDB_CONNECTION_STRING=''\n");
    let builder = start().environment(environment("valid.duckdb"));
    assert!(is_empty_address(&failed(builder.env_file(file))));
}

#[test]
fn test_empty_environment_uri_does_not_fall_back() {
    let builder = start().environment(environment(""));
    assert!(is_empty_address(&failed(builder)));
}

#[test]
fn test_missing_explicit_env_file_is_not_ignored() {
    let folder = Folder::new();
    let builder = start().connection_string("vectors.duckdb");
    let error = failed(builder.env_file(folder.path("missing")));
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

/// Python also refuses values that are no texts. Here the compiler does it.
#[test]
fn test_invalid_config_rejected_before_connection() {
    let error = failed(start().config("", "x"));
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("config"), "{error}");
}

#[tokio::test]
async fn test_uri_and_config_forwarded_to_single_duckdb_client_without_remote_credentials() {
    let opened = Opened::default();
    let builder = start().connection_string(Secret::from("md:example"));
    let builder = builder.config("motherduck_token", TOKEN);
    let store = opened.with(builder.config("threads", "2")).build().unwrap();
    for _ in 0..2 {
        let names = store.list_collections(&JsonMap::new()).await.unwrap();
        assert_eq!(names, Vec::<String>::new());
    }
    let [(address, config)] = opened.all().try_into().unwrap();
    assert!(!format!("{config:?}").contains(TOKEN));
    let config: Vec<_> = config
        .iter()
        .map(|(name, value)| (name.as_str(), value.expose()))
        .collect();
    assert_eq!(address, "md:example");
    assert_eq!(config, [("motherduck_token", TOKEN), ("threads", "2")]);
}

#[tokio::test]
async fn test_service_uri_from_environment_reaches_duckdb_without_remote_credentials() {
    let opened = Opened::default();
    let environment = environment("md:from-env").with("MOTHERDUCK_TOKEN", TOKEN);
    let store = opened.with(start().environment(environment));
    let store = store.build().unwrap();
    store.list_collections(&JsonMap::new()).await.unwrap();
    assert_eq!(opened.all(), [("md:from-env".to_owned(), Config::new())]);
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_duckdb_connection_config_is_applied_locally() {
    let folder = Folder::new();
    let store = folder.builder("configured.duckdb").config("threads", "2");
    let store = store.build().unwrap();
    let names = store.list_collections(&JsonMap::new()).await.unwrap();
    assert_eq!(names, Vec::<String>::new());
    let wrong = folder.builder("other.duckdb").config("no_such_option", "2");
    let wrong = wrong.build().unwrap();
    let error = wrong.list_collections(&JsonMap::new()).await.unwrap_err();
    assert!(error.to_string().contains("connection failed"), "{error}");
}

#[tokio::test]
async fn test_connection_failure_does_not_chain_unwrapped_secrets() {
    let builder = start()
        .connection_string("synthetic-address-secret")
        .config("motherduck_token", "synthetic-config-secret");
    let store = builder.opener(|address, config| {
        let token = config["motherduck_token"].expose();
        Err(format!(
            "Could not connect to {} with token {token}",
            address.expose()
        )
        .into())
    });
    let store = store.build().unwrap();
    let error = store.list_collections(&JsonMap::new()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.to_string().contains("DuckDB connection failed"));
    assert!(std::error::Error::source(&error).is_none());
    assert!(!format!("{error} {error:?}").contains("synthetic"));
}

#[test]
fn test_injected_client_rejects_conflicting_settings() {
    let with_database = || {
        let database = FakeDatabase::default();
        agent_framework_duckdb::DuckDbStore::builder().database(Arc::new(database))
    };
    with_database().build().unwrap();
    for builder in [
        with_database().connection_string("file.duckdb"),
        with_database().connection_string(""),
        with_database().config("threads", "2"),
        with_database().env_file("missing.env"),
        with_database().environment(environment("file.duckdb")),
        with_database().opener(|_, _| Ok(Box::new(Empty))),
    ] {
        let error = builder.build().err().unwrap();
        assert!(error.to_string().contains("cannot be combined"), "{error}");
    }
}

#[tokio::test]
async fn test_injected_connection_remains_caller_owned() {
    let database = FakeDatabase::default();
    let builder = agent_framework_duckdb::DuckDbStore::builder();
    let store = builder
        .database(Arc::new(database.clone()))
        .build()
        .unwrap();
    store.list_collections(&JsonMap::new()).await.unwrap();
    store.close().await;
    store.close().await;
    assert!(!database.events().contains(&Event::Close));
    let error = store.list_collections(&JsonMap::new()).await.unwrap_err();
    assert!(error.to_string().contains("closed"), "{error}");
}

/// A collection has no end of its own here, so only the store closes the connection.
#[tokio::test]
async fn test_store_collections_share_one_resolved_connection() {
    let opened = Opened::default();
    let store = opened.with(start().connection_string("shared.duckdb"));
    let store = store.build().unwrap();
    let child = open(&store, small("shared", []));
    child.ensure_exists().await.unwrap();
    drop(open(&store, small("other", [])));
    assert!(!child.exists().await.unwrap());
    assert_eq!(opened.all().len(), 1);
    store.close().await;
    let error = child.exists().await.unwrap_err();
    assert!(error.to_string().contains("closed"), "{error}");
}

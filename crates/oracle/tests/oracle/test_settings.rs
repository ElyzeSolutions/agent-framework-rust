//! Where the store finds its server. A connection that only remembers takes the place of the driver.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_oracle::{AccessToken, Connection, Login, OracleStore, OracleStoreBuilder};
use agent_framework_sql::testing::{Event, FakeDatabase};
use agent_framework_sql::{Row, SqlValue, Statement, driver_error};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::Collection;
use agent_framework_vectors::store::VectorStore;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::conftest::{Fields, record, write};

/// What a connection got, and with which parts it was opened.
#[derive(Clone, Default)]
struct Server {
    logins: Arc<Mutex<Vec<Login>>>,
    events: Arc<Mutex<Vec<&'static str>>>,
}

impl Server {
    fn with(&self, builder: OracleStoreBuilder) -> OracleStoreBuilder {
        let server = self.clone();
        builder.opener(move |login| {
            server.logins.lock().unwrap().push(login.clone());
            Ok(Box::new(server.clone()))
        })
    }

    fn logins(&self) -> Vec<Login> {
        self.logins.lock().unwrap().clone()
    }
}

impl Connection for Server {
    fn run(&mut self, statement: &Statement) -> Result<Vec<Row>> {
        if statement.values.first() == Some(&SqlValue::from("invalid")) {
            return Err(driver_error("Oracle", "caller failure"));
        }
        Ok(Vec::new())
    }

    fn commit(&mut self) -> Result<()> {
        self.events.lock().unwrap().push("commit");
        Ok(())
    }

    fn rollback(&mut self) -> Result<()> {
        self.events.lock().unwrap().push("rollback");
        Ok(())
    }
}

/// A builder that does not see the variables of the process.
fn start() -> OracleStoreBuilder {
    OracleStore::builder().environment(Environment::empty())
}

fn named() -> OracleStoreBuilder {
    start().dsn("dsn").user("user").password("password")
}

fn environment(variables: &[(&str, &str)]) -> Environment {
    let start = Environment::empty();
    variables.iter().fold(start, |environment, (name, value)| {
        environment.with(format!("ORACLE_{name}"), *value)
    })
}

/// Lists the collections, so that the store connects.
async fn list(store: &OracleStore) -> Result<Vec<String>> {
    store.list_collections(&JsonMap::new()).await
}

/// The parts with which this store opens a connection.
async fn login_of(builder: OracleStoreBuilder) -> Login {
    let server = Server::default();
    let store = server.with(builder).build().unwrap();
    assert!(server.logins().is_empty());
    list(&store).await.unwrap();
    let [login] = server.logins().try_into().unwrap();
    login
}

fn shown(secret: Option<&Secret>) -> Option<&str> {
    secret.map(Secret::expose)
}

/// The address, the user and the password.
fn parts(login: &Login) -> [Option<&str>; 3] {
    [&login.dsn, &login.user, &login.password].map(|part| shown(part.as_ref()))
}

fn failed(builder: OracleStoreBuilder) -> Error {
    let builder = builder.opener(|_| panic!("the store connects"));
    builder.build().err().unwrap()
}

/// A folder that goes away at the end of the test.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("af-oracle-{}", Uuid::new_v4().simple()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn test_public_settings_mask_password() {
    let environment = environment(&[
        ("DSN", "localhost/service"),
        ("USER", "example"),
        ("PASSWORD", "private-value"),
        ("WALLET_LOCATION", "/wallet"),
        ("WALLET_PASSWORD", "wallet-private-value"),
    ]);
    let settings = Settings::new("ORACLE_").with_environment(environment.clone());
    assert!(!format!("{settings:?}").contains("private-value"));
    let login = login_of(start().environment(environment)).await;
    let expected = ["localhost/service", "example", "private-value"].map(Some);
    assert_eq!(parts(&login), expected);
    assert_eq!(login.wallet_location.as_deref(), Some("/wallet"));
    let password = shown(login.wallet_password.as_ref());
    assert_eq!(password, Some("wallet-private-value"));
    assert!(!format!("{login:?}").contains("private-value"));
    assert!(!login.password.unwrap().to_string().contains("private"));
}

#[tokio::test]
async fn test_explicit_credentials_precede_file_and_environment() {
    let folder = Folder::new();
    let text = "ORACLE_DSN=file\nORACLE_USER=file\nORACLE_PASSWORD=file\n";
    let file = folder.file("oracle.env", text);
    let names = ["DSN", "USER", "PASSWORD"].map(|name| (name, "environment"));
    for password in [
        "explicit-password".into(),
        Secret::from("explicit-password"),
    ] {
        let builder = start().environment(environment(&names)).env_file(&file);
        let builder = builder.dsn("explicit").user("explicit").password(password);
        let login = login_of(builder).await;
        let expected = ["explicit", "explicit", "explicit-password"].map(Some);
        assert_eq!(parts(&login), expected);
    }
}

/// A file with another encoding than UTF-8 is an error, and never a reason to take the next place.
#[tokio::test]
async fn test_selected_file_precedes_environment_and_supports_encoding() {
    let folder = Folder::new();
    let text = "ORACLE_DSN=file\nORACLE_USER=é\nORACLE_PASSWORD=file\nORACLE_WALLET_PASSWORD=file-wallet\n";
    let names = ["DSN", "USER", "PASSWORD", "WALLET_PASSWORD"].map(|name| (name, "environment"));
    let builder = || start().environment(environment(&names));
    let file = folder.file("oracle.env", text);
    let login = login_of(builder().env_file(file)).await;
    assert_eq!(parts(&login), ["file", "é", "file"].map(Some));
    assert_eq!(shown(login.wallet_password.as_ref()), Some("file-wallet"));
    assert!(!format!("{login:?}").contains("file-wallet"));
    let wide: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    failed(builder().env_file(folder.file("wide.env", wide)));
}

/// No other test of this program uses the current folder.
#[tokio::test]
async fn test_environment_without_implicit_dotenv() {
    let folder = Folder::new();
    folder.file(
        ".env",
        "ORACLE_DSN=must-not-read\nORACLE_CONFIG_DIR=must-not-read\n",
    );
    let before = std::env::current_dir().unwrap();
    std::env::set_current_dir(&folder.0).unwrap();
    let names = ["DSN", "USER", "PASSWORD"].map(|name| (name, "environment"));
    let login = login_of(start().environment(environment(&names))).await;
    std::env::set_current_dir(before).unwrap();
    assert_eq!(parts(&login), ["environment"; 3].map(Some));
    assert_eq!(login.config_dir, None);
}

#[test]
fn test_invalid_pool_parameter_fails_without_connecting() {
    for (value, expected) in [
        ("not-an-integer", "ORACLE_MAX"),
        ("0", "max"),
        ("-1", "MAX"),
    ] {
        let error = failed(named().environment(environment(&[("MAX", value)])));
        assert!(error.to_string().contains(expected), "{error}");
    }
    assert_eq!(
        failed(named().max_connections(0)).kind(),
        ErrorKind::InvalidValue
    );
}

#[test]
fn test_empty_named_connection_values_fail_without_connecting() {
    let names = ["DSN", "USER", "PASSWORD"].map(|name| (name, "environment"));
    for (builder, name) in [
        (named().dsn(""), "dsn"),
        (named().user(" "), "user"),
        (named().password(""), "password"),
    ] {
        let error = failed(builder.environment(environment(&names)));
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert_eq!(error.message(), format!("{name} must not be empty."));
    }
}

#[test]
fn test_missing_selected_file_is_not_ignored() {
    let folder = Folder::new();
    let error = failed(named().env_file(folder.0.join("missing.env")));
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

#[tokio::test]
async fn test_borrowed_client_ignores_connection_options() {
    let options: [fn(OracleStoreBuilder) -> OracleStoreBuilder; 7] = [
        |builder| builder.dsn(""),
        |builder| builder.user(""),
        |builder| builder.password(""),
        |builder| builder.max_connections(0),
        |builder| builder.env_file("missing.env"),
        |builder| builder.opener(|_| panic!("the store connects")),
        |builder| {
            builder
                .dsn("ignored")
                .user("ignored")
                .password("ignored")
                .env_file("missing.env")
        },
    ];
    for option in options {
        let database = FakeDatabase::default();
        let wrong = environment(&[("MAX", "not-an-integer")]);
        let builder = option(OracleStore::builder().environment(wrong));
        let store = builder.database(Arc::new(database.clone()));
        let store = store.build().unwrap();
        list(&store).await.unwrap();
        store.close().await;
        store.close().await;
        assert!(matches!(&database.events()[..], [Event::Query(_)]));
    }
}

#[tokio::test]
async fn test_borrowed_client_bypasses_settings_and_remains_open() {
    let database = FakeDatabase::default();
    let builder = OracleStore::builder().database(Arc::new(database.clone()));
    let store = builder.build().unwrap();
    store.close().await;
    store.close().await;
    assert_eq!(database.events(), Vec::new());
    assert!(
        list(&store)
            .await
            .unwrap_err()
            .to_string()
            .contains("closed")
    );
}

/// A collection has no end of its own here.
#[tokio::test]
async fn test_store_shares_client_without_rereading_settings() {
    let server = Server::default();
    let store = server.with(named()).build().unwrap();
    let definition = Fields::default().definition();
    let items = Collection::<Value>::open(&store, None, definition).unwrap();
    items.exists().await.unwrap();
    drop(items.clone());
    list(&store).await.unwrap();
    assert_eq!(server.logins().len(), 1);
    store.close().await;
    let error = items.exists().await.unwrap_err();
    assert!(error.to_string().contains("closed"), "{error}");
}

#[tokio::test]
async fn test_owned_pool_is_lazy_and_closed_once() {
    let server = Server::default();
    let store = server.with(named()).build().unwrap();
    assert!(server.logins().is_empty());
    for _ in 0..2 {
        list(&store).await.unwrap();
    }
    let logins = server.logins();
    assert_eq!(logins.len(), 1);
    assert_eq!(parts(&logins[0]), ["dsn", "user", "password"].map(Some));
    store.close().await;
    store.close().await;
    assert!(
        list(&store)
            .await
            .unwrap_err()
            .to_string()
            .contains("closed")
    );
    assert_eq!(server.logins().len(), 1);
}

#[tokio::test]
async fn test_absent_named_connection_values_are_deferred_to_driver() {
    let login = login_of(start()).await;
    assert_eq!(parts(&login), [None; 3]);
    assert!(login.access_token.is_none());
    // The driver says what it needs.
    let error = list(&start().build().unwrap()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    let source = std::error::Error::source(&error).unwrap().to_string();
    assert!(
        source.contains("ORACLE_DSN") || source.contains("no user"),
        "{source}"
    );
}

#[tokio::test]
async fn test_access_token_auth_does_not_require_user_or_password() {
    let variables = [("DSN", "dsn"), ("ACCESS_TOKEN", "environment-token")];
    let login = login_of(start().environment(environment(&variables))).await;
    assert_eq!(parts(&login), [Some("dsn"), None, None]);
    assert!(!format!("{login:?}").contains("environment-token"));
    let token = login.access_token.unwrap();
    assert_eq!(token.token.expose(), "environment-token");
    assert!(token.private_key.is_none());
}

#[tokio::test]
async fn test_explicit_access_token_preserves_tuple_and_callable_forms() {
    let environment = environment(&[("ACCESS_TOKEN", "environment-token")]);
    let builder = start().dsn("dsn").environment(environment);
    let builder = builder.access_token(|| {
        let token = AccessToken::new("token").private_key("private-key");
        Box::pin(std::future::ready(Ok(token)))
    });
    let token = login_of(builder).await.access_token.unwrap();
    assert_eq!(token.token.expose(), "token");
    assert_eq!(shown(token.private_key.as_ref()), Some("private-key"));
}

#[tokio::test]
async fn test_host_and_service_name_do_not_require_dsn() {
    let variables = [("HOST", "db.example.com"), ("SERVICE_NAME", "service")];
    let builder = start().user("user").password("password");
    let login = login_of(builder.environment(environment(&variables))).await;
    let address = "tcp://db.example.com:1521/service";
    assert_eq!(parts(&login), [address, "user", "password"].map(Some));
}

/// The builder has one way for each part, so only the environment comes after it.
#[tokio::test]
async fn test_public_pool_parameters_precedence() {
    let variables = [
        ("DSN", "environment-dsn"),
        ("USER", "environment-user"),
        ("PASSWORD", "environment-password"),
        ("ACCESS_TOKEN", "environment-token"),
        ("HOST", "environment-host"),
        ("MAX", "not-an-integer"),
    ];
    let builder = named().environment(environment(&variables));
    let login = login_of(builder.max_connections(2)).await;
    assert_eq!(parts(&login), ["dsn", "user", "password"].map(Some));
    // Else the driver would take the token and forget the password.
    assert!(login.access_token.is_none());
}

/// A connection opens when an operation needs it, so the lowest number of Python has no meaning here.
#[tokio::test]
async fn test_owned_pool_forwards_typed_environment_parameters() {
    let variables = [
        ("DSN", "dsn"),
        ("USER", "user"),
        ("PASSWORD", "password"),
        ("MIN", "1"),
        ("MAX", "8"),
        ("TCP_CONNECT_TIMEOUT", "1.5"),
        ("WALLET_LOCATION", "/wallet"),
        ("WALLET_PASSWORD", "wallet-password"),
        ("HOME", "/ignored"),
    ];
    let login = login_of(start().environment(environment(&variables))).await;
    assert_eq!(parts(&login), ["dsn", "user", "password"].map(Some));
    assert_eq!(login.connect_timeout, Duration::from_millis(1500));
    assert_eq!(login.wallet_location.as_deref(), Some("/wallet"));
    let password = shown(login.wallet_password.as_ref());
    assert_eq!(password, Some("wallet-password"));
}

#[tokio::test]
async fn test_owned_pool_uses_driver_factory_without_connecting() {
    let builder = start().dsn("localhost:1521/unused");
    let store = builder.user("unused").password("unused").build().unwrap();
    store.close().await;
    assert!(list(&store).await.is_err());
}

/// A database of the program gets the same calls, and it says itself what they do.
#[tokio::test]
async fn test_pooled_writes_commit_or_rollback_but_borrowed_connection_does_not() {
    let server = Server::default();
    let store = server.with(named()).build().unwrap();
    let definition = Fields::default().definition();
    let items = Collection::<Value>::open(&store, None, definition).unwrap();
    write(&items, &[record("one", json!({}))]).await.unwrap();
    assert_eq!(*server.events.lock().unwrap(), ["commit"]);
    let error = write(&items, &[record("invalid", json!({}))]).await;
    let error = error.unwrap_err();
    let source = std::error::Error::source(&error).unwrap();
    assert_eq!(source.to_string(), "caller failure");
    assert_eq!(*server.events.lock().unwrap(), ["commit", "rollback"]);
}

#[tokio::test]
async fn test_driver_connection_failure_is_chained_without_leaking_credentials() {
    let refused = |_: &Login| Err(driver_error("Oracle", "connection refused"));
    let store = named().opener(refused).build().unwrap();
    let error = list(&store).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.to_string().contains("Oracle operation failed"));
    let source = std::error::Error::source(&error).unwrap();
    assert_eq!(source.to_string(), "connection refused");

    // The driver itself, with a port that nobody has.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let builder = start().dsn(format!("127.0.0.1:{port}/private-service"));
    let builder = builder.user("private-user").password("private-password");
    let error = list(&builder.build().unwrap()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    let source = std::error::Error::source(&error).unwrap();
    assert!(source.to_string().contains("no connection"), "{source}");
    assert!(!format!("{error} {error:?}").contains("private-"));
}

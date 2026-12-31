//! Where the address comes from. Each address is a port of this computer, so a test sees which one the store takes.

use std::path::PathBuf;
use std::time::Duration;

use agent_framework_core::{Environment, Secret};
use agent_framework_sql_server::{SqlServerStore, SqlServerStoreBuilder};
use agent_framework_types::{Error, ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::timeout;
use uuid::Uuid;

const VARIABLE: &str = "SQL_SERVER_CONNECTION_STRING";
const OTHER: &str = "Server=environment;PWD=private-test-value";

/// A port that takes connections and closes them.
struct Server(TcpListener);

impl Server {
    async fn new() -> Self {
        Self(TcpListener::bind("127.0.0.1:0").await.unwrap())
    }

    fn address(&self) -> String {
        let port = self.0.local_addr().unwrap().port();
        format!("Server=127.0.0.1,{port};Database=test;UID=a;PWD=private-test-value")
    }

    /// True when the store connects here.
    async fn is_asked_by(&self, builder: SqlServerStoreBuilder) -> bool {
        let store = builder.build().unwrap();
        let options = JsonMap::new();
        let accept = async {
            let accepted = timeout(Duration::from_secs(5), self.0.accept()).await;
            let (mut stream, _) = accepted.ok()?.ok()?;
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
    fn new(address: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{}.env", Uuid::new_v4()));
        std::fs::write(&path, format!("{VARIABLE}='{address}'\n")).unwrap();
        Self(path)
    }
}

impl Drop for EnvFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn failed(builder: SqlServerStoreBuilder) -> Error {
    builder.build().err().unwrap()
}

#[tokio::test]
async fn test_settings_priority_and_secret_masking() {
    let server = Server::new().await;
    let start = SqlServerStore::builder;
    let value = Secret::from(server.address());
    assert_eq!(value.to_string(), "**********");
    assert!(!format!("{value:?}").contains("private-test-value"));
    let wrong = EnvFile::new("Server=file");
    let explicit = start().environment(environment(OTHER)).env_file(&wrong.0);
    assert!(server.is_asked_by(explicit.connection_string(value)).await);
    let right = EnvFile::new(&server.address());
    let file = start().environment(environment(OTHER)).env_file(&right.0);
    assert!(server.is_asked_by(file).await);
    let variable = start().environment(environment(&server.address()));
    assert!(server.is_asked_by(variable).await);
}

#[test]
fn test_settings_require_explicit_file_or_environment() {
    let error = failed(SqlServerStore::builder().environment(Environment::empty()));
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.to_string().contains(VARIABLE), "{error}");
    let empty = SqlServerStore::builder().environment(environment(OTHER));
    let error = failed(empty.connection_string(""));
    assert!(error.to_string().contains("must not be empty"), "{error}");
    let missing = std::env::temp_dir().join(format!("{}.env", Uuid::new_v4()));
    let builder = SqlServerStore::builder().connection_string(OTHER);
    let error = failed(builder.env_file(missing));
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

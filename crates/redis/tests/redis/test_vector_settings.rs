//! `test_vector_settings.py`: the address of the server.
//!
//! A test gives its own variables. Changing the variables of the process would disturb the tests beside it.

use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_redis::redis::Client;
use agent_framework_redis::{RedisConnection, RedisSettings, RedisStore};
use agent_framework_types::{Error, ErrorKind, Result};
use tempfile::NamedTempFile;

use crate::records::{Table, definition};
use crate::support::Fake;

fn variable(url: &str) -> Settings {
    Settings::new("REDIS_").with_environment(Environment::empty().with("REDIS_URL", url))
}

/// A file that goes away at the end of the test.
fn file(bytes: &[u8]) -> NamedTempFile {
    let file = NamedTempFile::new().unwrap();
    std::fs::write(file.path(), bytes).unwrap();
    file
}

fn store(settings: &RedisSettings) -> Result<RedisStore> {
    RedisStore::new(RedisConnection::new(settings)?)
}

/// Where a store connects to, and the number of its database.
fn check(settings: &RedisSettings, address: &str) {
    let text = format!("{:?}", store(settings).unwrap());
    let expected = format!("address: \"{address}\", database: 0,");
    assert!(text.contains(&expected), "{text}");
}

fn refused(url: &str) -> Error {
    let error = store(&RedisSettings::new().url(url)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{url}");
    error
}

#[test]
fn test_default_connection_settings() {
    check(&RedisSettings::new(), "localhost:6379");
}

#[test]
fn test_connection_settings_from_environment() {
    let settings = RedisSettings::new().or_from(&variable("redis://environment:6380/0"));
    check(&settings.unwrap(), "environment:6380");
}

#[test]
fn test_explicit_url_overrides_environment_and_file() {
    let file = file(b"REDIS_URL=redis://file:6382/0\n");
    let settings = variable("redis://environment:6380/0").with_env_file(file.path());
    let url = "redis://explicit:6381/0";
    for explicit in [
        RedisSettings::new().url(url),
        RedisSettings::new().url(Secret::new(url)),
    ] {
        let settings = explicit.or_from(settings.as_ref().unwrap());
        check(&settings.unwrap(), "explicit:6381");
    }
}

#[test]
fn test_explicit_env_file_overrides_environment() {
    let text = "REDIS_URL=redis://file:6382/0\n";
    let bytes = text.encode_utf16().flat_map(u16::to_le_bytes);
    let bytes: Vec<u8> = [0xff, 0xfe].into_iter().chain(bytes).collect();
    let file = file(&bytes);
    let settings = variable("redis://environment:6380/0").with_env_file(file.path());
    let settings = RedisSettings::new().or_from(&settings.unwrap());
    check(&settings.unwrap(), "file:6382");
}

#[test]
fn test_explicit_missing_env_file_fails() {
    let folder = tempfile::tempdir().unwrap();
    let settings = variable("").with_env_file(folder.path().join("missing.env"));
    let error = settings.unwrap_err();
    assert!(error.message().contains("missing.env"), "{error}");
}

#[test]
fn test_invalid_url_does_not_fall_back_to_localhost() {
    for url in ["", "not-a-redis-url"] {
        let settings = RedisSettings::new().or_from(&variable(url)).unwrap();
        let error = store(&settings).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{url}");
    }
}

#[test]
fn test_incompatible_client_encoding_rejected_before_io() {
    for options in [
        "encoding=ascii&encoding_errors=ignore",
        "encoding=latin-1",
        "encoding=utf-8-sig",
        "encoding=not-an-encoding",
        "encoding_errors=ignore",
        "encoding_errors=replace",
        "encoding_errors=surrogatepass",
    ] {
        let error = refused(&format!("redis://localhost:6379?{options}"));
        assert!(error.message().contains("strict UTF-8"), "{error}");
    }
}

#[test]
fn test_strict_utf8_aliases_accepted() {
    for encoding in ["utf-8", "utf8", "UTF_8"] {
        let url = format!("redis://localhost:6379/0?encoding={encoding}&encoding_errors=strict");
        check(&RedisSettings::new().url(url), "localhost:6379");
    }
}

#[test]
fn test_nonzero_database_rejected_before_io() {
    let numbers = [-1, 1, 2, 3, 4];
    let paths = numbers.map(|number| format!("redis://localhost:6379/{number}"));
    let options = numbers.map(|number| format!("redis://localhost:6379/0?db={number}"));
    for url in paths.iter().chain(&options) {
        let error = refused(url);
        assert!(error.message().contains("require database 0"), "{error}");
    }
    for number in numbers {
        let client = Client::open(format!("redis://localhost:6379/{number}")).unwrap();
        let error = RedisStore::new(RedisConnection::with_client(&client)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("require database 0"), "{error}");
    }
}

#[test]
fn test_resolved_database_zero_accepted() {
    for url in ["redis://localhost:6379/0", "redis://localhost:6379/2?db=0"] {
        check(&RedisSettings::new().url(url), "localhost:6379");
    }
}

/// The address is read one time, for the store. All its collections use the connections of the store.
#[tokio::test]
async fn test_store_created_collection_reuses_resolved_client() {
    let fake = Fake::new().await;
    let settings = RedisSettings::new()
        .or_from(&variable(&fake.url()))
        .unwrap();
    let store = store(&settings).unwrap();
    for name in ["one", "two"] {
        let table = Table::open(&store, name, definition()).unwrap();
        assert!(!table.exists().await.unwrap());
    }
    assert_eq!(fake.connections(), 1);
}

#[test]
fn test_settings_mask_credentials_and_export_namespace() {
    let url = "redis://user:dummy-password@localhost:6379";
    let settings = RedisSettings::new().or_from(&variable(url)).unwrap();
    assert_eq!(settings.url.as_ref().map(Secret::expose), Some(url));
    let store = store(&settings).unwrap();
    for text in [format!("{settings:?}"), format!("{store:?}")] {
        assert!(!text.contains("dummy-password"), "{text}");
    }
}

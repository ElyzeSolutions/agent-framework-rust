//! The address, the key and the token.
//!
//! A test gives its own variables. Changing the variables of the process would disturb the tests beside it.

use std::path::PathBuf;

use agent_framework_azure_ai_search::{AzureSearchSettings, AzureSearchStore, SearchConnection};
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::Search;

use crate::support::wire::one_answer;
use crate::support::{Embedder, PREVIEW, Person, definition, find, last, open, preview, service};

const ENDPOINT: &str = "https://example.search.windows.net";

fn environment(endpoint: &str, key: &str) -> Settings {
    let variables = Environment::empty()
        .with("AZURE_SEARCH_ENDPOINT", endpoint)
        .with("AZURE_SEARCH_API_KEY", key);
    Settings::new("AZURE_SEARCH_").with_environment(variables)
}

/// A file that goes away at the end of the test.
struct File(PathBuf);

impl File {
    fn utf_16(text: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{}.env", uuid::Uuid::new_v4()));
        let bytes = text.encode_utf16().flat_map(u16::to_le_bytes);
        let bytes: Vec<u8> = [0xff, 0xfe].into_iter().chain(bytes).collect();
        std::fs::write(&path, bytes).unwrap();
        Self(path)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.0));
    }
}

fn key(settings: &AzureSearchSettings) -> Option<&str> {
    settings.api_key.as_ref().map(Secret::expose)
}

#[test]
fn test_secret_settings_and_credential_ownership() {
    let settings = AzureSearchSettings::new().api_key("explicit-key");
    let settings = settings
        .or_from(&environment(ENDPOINT, "environment-key"))
        .unwrap();
    assert_eq!(key(&settings), Some("explicit-key"));
    SearchConnection::with_key(&settings).unwrap();
    let person = Person::new("token");
    SearchConnection::with_token(&settings, person.clone()).unwrap();
    assert_eq!(person.asked(), 0);
    let settings = AzureSearchSettings::new().api_key("key");
    let error = SearchConnection::with_key(&settings).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}

#[tokio::test]
async fn test_valid_query_credential_not_called_or_closed_during_construction() {
    let service = service();
    let person = Person::new("token");
    let store = AzureSearchStore::new(preview(&service).for_person(person.clone()));
    let table = open(&store, definition()).unwrap();
    drop((store, table));
    assert_eq!(person.asked(), 0);
    assert!(service.seen().is_empty());
}

/// The request on the wire has the address and the key of the settings.
#[tokio::test]
async fn test_constructor_settings_precedence_and_encoding() {
    for source in ["explicit", "file", "environment"] {
        let (address, request) = one_answer("{}").await;
        let of = |name: &str| {
            if name == source {
                address.clone()
            } else {
                format!("https://{name}.search.windows.net")
            }
        };
        let file = File::utf_16(&format!(
            "AZURE_SEARCH_ENDPOINT={}\nAZURE_SEARCH_API_KEY=file-key\n",
            of("file")
        ));
        let mut settings = environment(&of("environment"), "environment-key");
        if source != "environment" {
            settings = settings.with_env_file(&file.0).unwrap();
        }
        let mut given = AzureSearchSettings::new();
        if source == "explicit" {
            given = given.endpoint(of("explicit")).api_key("explicit-key");
        }
        let settings = given.or_from(&settings).unwrap();
        assert_eq!(settings.endpoint.as_deref(), Some(address.as_str()));
        let store = AzureSearchStore::new(SearchConnection::with_key(&settings).unwrap());
        let table = open(&store, definition()).unwrap();
        assert!(table.exists().await.unwrap());
        let request = request.await.unwrap();
        let line = "get /indexes('test-index')?api-version=2026-04-01 http/1.1\r\n";
        assert!(request.starts_with(line), "{request}");
        let header = format!("\r\napi-key: {source}-key\r\n");
        assert!(request.contains(&header), "{request}");
    }
}

#[test]
fn test_constructor_api_key_settings_use_secret_string() {
    for given in [Secret::from("explicit-key"), "explicit-key".into()] {
        let settings = AzureSearchSettings::new().endpoint(ENDPOINT).api_key(given);
        assert_eq!(key(&settings), Some("explicit-key"));
        assert!(!format!("{settings:?}").contains("explicit-key"));
        let connection = SearchConnection::with_key(&settings).unwrap();
        assert!(!format!("{connection:?}").contains("explicit-key"));
        let store = AzureSearchStore::new(connection);
        assert!(!format!("{store:?}").contains("explicit-key"));
    }
}

#[tokio::test]
async fn test_constructor_explicit_credential_overrides_environment_key() {
    let (address, request) = one_answer("{}").await;
    let settings = environment(&address, "unused-environment-key");
    let settings = AzureSearchSettings::new().or_from(&settings).unwrap();
    let connection = SearchConnection::with_token(&settings, Person::new("a-token")).unwrap();
    let table = open(&AzureSearchStore::new(connection), definition()).unwrap();
    table.exists().await.unwrap();
    let request = request.await.unwrap();
    assert!(request.contains("\r\nauthorization: bearer a-token\r\n"));
    assert!(!request.contains("api-key"), "{request}");
}

#[test]
fn test_constructor_settings_failures_match() {
    for settings in [
        AzureSearchSettings::new(),
        AzureSearchSettings::new().endpoint(ENDPOINT),
    ] {
        let empty = Settings::new("AZURE_SEARCH_").with_environment(Environment::empty());
        let settings = settings.or_from(&empty).unwrap();
        let error = SearchConnection::with_key(&settings).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    }
    let path = std::env::temp_dir().join("missing-search-settings.env");
    let error = Settings::new("AZURE_SEARCH_").with_env_file(path);
    let error = error.unwrap_err().to_string();
    assert!(error.contains("missing-search-settings.env"), "{error}");
}

#[tokio::test]
async fn test_store_collections_reuse_resolved_clients_without_settings() {
    let service = service();
    let person = Person::new("token");
    let store = AzureSearchStore::new(preview(&service).for_person(person.clone()));
    let embedder = Embedder::new(&[1.0, 0.0, 0.0]);
    let table = open(&store, definition()).unwrap();
    let table = table.with_embedder(embedder.clone());
    find(&table, Search::text("hotel")).await.unwrap();
    assert_eq!(embedder.asked().len(), 1);
    assert_eq!(person.asked(), 1);
    assert_eq!(service.seen()[0].param("api-version"), Some(PREVIEW));
    assert_eq!(last(&service)["vectorQueries"][0]["kind"], "vector");
}

//! Settings, and the first use.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_cosmos::{Credential, TokenCredential};

use super::*;
use crate::test_cosmos_history_provider::{ENDPOINT, KEY};

struct Token;

impl TokenCredential for Token {
    fn token<'a>(
        &'a self,
        _: &'a str,
    ) -> BoxFuture<'a, Result<String, Box<dyn std::error::Error + Send + Sync>>> {
        Box::pin(async { Ok("token-1".into()) })
    }
}

#[test]
fn test_init_uses_provided_container_client() {
    let storage = storage(&Fake::new());
    let names = (storage.database_name(), storage.container_name());
    assert_eq!(names, ("", ""));
}

#[test]
fn test_init_uses_provided_cosmos_client() {
    let storage = with_client(&Fake::new()).build().unwrap();
    let names = (storage.database_name(), storage.container_name());
    assert_eq!(names, ("db1", "checkpoints"));
}

#[test]
fn test_init_missing_required_settings_raises() {
    let builder = CosmosCheckpointStorage::builder().environment(Environment::empty());
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("database_name"), "{error}");
}

#[tokio::test]
async fn test_init_constructs_client_with_credential() {
    // "env-key" in base64.
    let environment = Environment::empty().with("AZURE_COSMOS_KEY", "ZW52LWtleQ==");
    let mut signatures = Vec::new();
    for credential in [
        None,
        Some(Credential::key(KEY).unwrap()),
        Some(Credential::token(Token)),
    ] {
        let fake = Fake::new();
        let mut builder = CosmosCheckpointStorage::builder()
            .endpoint(ENDPOINT)
            .transport(Arc::new(fake.clone()))
            .database("db1")
            .container(TABLE)
            .environment(environment.clone());
        if let Some(credential) = credential {
            builder = builder.credential(credential);
        }
        builder.build().unwrap().list_ids("wf").await.unwrap();
        signatures.push(fake.seen()[0].header("authorization").to_owned());
    }
    assert!(signatures[0].starts_with("type%3Dmaster%26ver%3D1.0%26sig%3D"));
    assert!(signatures[1].starts_with("type%3Dmaster%26ver%3D1.0%26sig%3D"));
    assert_ne!(signatures[0], signatures[1]);
    assert_eq!(signatures[2], "type%3Daad%26ver%3D1.0%26sig%3Dtoken-1");
}

#[tokio::test]
async fn test_init_creates_database_and_container() {
    let fake = Fake::new();
    let builder = with_client(&fake).database("new").container("custom");
    let storage = builder.build().unwrap();
    storage.list_ids("wf").await.unwrap();
    storage.list_ids("wf").await.unwrap();
    assert_eq!(fake.databases(), ["db1", "new"]);
    let creations = fake.creations();
    assert_eq!(creations.len(), 1);
    assert_eq!(creations[0].body["id"], "custom");
    let paths = &creations[0].body["partitionKey"]["paths"];
    assert_eq!(*paths, json!(["/workflow_name"]));
}

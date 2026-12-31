//! For which tenant the credential is asked.

use std::time::{Duration, SystemTime};

use agent_framework_purview::model::{
    Activity, ActivityMetadata, AppMetadata, ContentEntry, ContentToProcess, DeviceMetadata,
    PolicyLocation, ProcessContentRequest, ProtectedAppMetadata, PurviewContent,
};
use agent_framework_purview::{PurviewClient, PurviewFailure, PurviewSettings};
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_transport::{
    AccessToken, BoxFuture, CachedCredential, CredentialError, OneTenant, TokenCredential,
    TokenSource, token_from,
};
use serde_json::json;

use crate::support::USER;

struct Login;

async fn give(token: String) -> Result<AccessToken, CredentialError> {
    tokio::task::yield_now().await;
    Ok(AccessToken {
        token,
        expires_on: SystemTime::now() + Duration::from_hours(1),
        refresh_on: None,
    })
}

impl TokenSource for Login {
    fn fetch<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<AccessToken, CredentialError>> {
        Box::pin(give("home".to_owned()))
    }

    fn fetch_of_tenant<'a>(
        &'a self,
        _: &'a str,
        tenant: &'a str,
    ) -> BoxFuture<'a, Result<AccessToken, CredentialError>> {
        Box::pin(give(tenant.to_owned()))
    }
}

fn client(credential: impl TokenCredential + 'static) -> (FakeTransport, PurviewClient) {
    let service = FakeTransport::new().otherwise(HttpReply::json(&json!({})));
    let settings = PurviewSettings::new("Test App");
    let client = PurviewClient::with_transport(service.clone(), credential, &settings);
    (service, client)
}

fn question(tenant: &str) -> ProcessContentRequest {
    let (name, version) = ("Test App".to_owned(), "1.0".to_owned());
    let text = PurviewContent::text("Hello");
    let content = ContentToProcess {
        content_entries: vec![ContentEntry::conversation("message", text, "Test")],
        activity_metadata: ActivityMetadata {
            activity: Activity::UPLOAD_TEXT,
        },
        device_metadata: DeviceMetadata::default(),
        protected_app_metadata: ProtectedAppMetadata {
            name: name.clone(),
            version: version.clone(),
            application_location: PolicyLocation::new(PolicyLocation::APPLICATION, "app"),
        },
        integrated_app_metadata: AppMetadata { name, version },
    };
    ProcessContentRequest::new(content, USER, tenant)
}

#[tokio::test]
async fn each_check_has_the_token_of_its_tenant() {
    let (service, client) = client(CachedCredential::new(Login));
    let tenants = ["tenant-a", "tenant-b", "tenant-a", "tenant-b"];
    let checks = tenants.map(|tenant| {
        let client = &client;
        async move { client.process_content(&question(tenant)).await.unwrap() }
    });
    futures_util::future::join_all(checks).await;
    let sent = service.sent();
    let mut tokens: Vec<_> = sent
        .iter()
        .map(|request| request.headers["authorization"].to_str().unwrap())
        .collect();
    tokens.sort_unstable();
    let expected = ["tenant-a", "tenant-a", "tenant-b", "tenant-b"];
    assert_eq!(tokens, expected.map(|tenant| format!("Bearer {tenant}")));
}

#[tokio::test]
async fn a_credential_without_tenants_is_an_error_before_the_request() {
    let simple = || token_from(|| async { Ok("simple".to_owned()) });
    let (service, unnamed) = client(simple());
    let error = unnamed.process_content(&question("tenant-a")).await;
    let error = error.unwrap_err();
    let failure = PurviewFailure::of(&error);
    assert_eq!(failure, Some(PurviewFailure::Authentication));
    let source = std::error::Error::source(&error).unwrap().to_string();
    assert!(source.contains("cannot choose a tenant"), "{source}");
    assert_eq!(service.paths(), Vec::<String>::new());

    let (service, named) = client(OneTenant::new("tenant-a", simple()));
    named.process_content(&question("tenant-a")).await.unwrap();
    assert_eq!(service.paths().len(), 1);
    let error = named.process_content(&question("tenant-b")).await;
    let failure = PurviewFailure::of(&error.unwrap_err());
    assert_eq!(failure, Some(PurviewFailure::Authentication));
    assert_eq!(service.paths().len(), 1);
}

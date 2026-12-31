//! Each way to sign in alone.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_transport::TokenCredential as _;
use azure_core::http::StatusCode;

use super::fakes::{FakeProgram, FakeService, OTHER_TENANT, OwnCredential, SCOPE, TENANT, TOKEN};
use crate::AzureCredential;

const HOUR: Duration = Duration::from_hours(1);

fn app() -> Environment {
    Environment::empty()
        .with("AZURE_TENANT_ID", TENANT)
        .with("AZURE_CLIENT_ID", "my-app")
        .with("AZURE_CLIENT_SECRET", "a-private-secret")
}

#[tokio::test]
async fn many_callers_start_az_one_time() {
    let az = FakeProgram::signed_in(HOUR);
    let credential = AzureCredential::cli_with(Arc::<FakeProgram>::clone(&az));
    let clone = credential.clone();
    let (one, two, three) = tokio::join!(
        credential.token(SCOPE),
        clone.token(SCOPE),
        credential.token(SCOPE)
    );
    for token in [one, two, three, clone.token(SCOPE).await] {
        assert_eq!(token.unwrap(), TOKEN);
    }
    assert_eq!(az.runs(), 1);
    assert!(az.commands.lock().unwrap()[0].contains(&format!("--scope {SCOPE}")));
}

/// A token is replaced five minutes before its end.
#[tokio::test]
async fn an_old_token_is_renewed_early() {
    let az = FakeProgram::signed_in(Duration::from_mins(4));
    let credential = AzureCredential::cli_with(Arc::<FakeProgram>::clone(&az));
    for runs in 1..=2 {
        assert_eq!(credential.token(SCOPE).await.unwrap(), TOKEN);
        assert_eq!(az.runs(), runs);
    }
}

#[tokio::test]
async fn az_and_azd_get_the_tenant() {
    let program = FakeProgram::signed_in(HOUR);
    let az = AzureCredential::cli_with(Arc::<FakeProgram>::clone(&program));
    az.token(SCOPE).await.unwrap();
    az.token_of_tenant(SCOPE, TENANT).await.unwrap();
    let commands = program.commands.lock().unwrap().clone();
    assert!(!commands[0].contains("--tenant"), "{commands:?}");
    assert!(commands[1].contains(&format!("--tenant {TENANT}")));
    // A tenant can come from a request, and it goes into a command.
    let bad = az.token_of_tenant(SCOPE, "x; rm -r /").await;
    assert!(bad.is_err());
    assert_eq!(program.runs(), 2);
}

/// `az` can wait for a person or for a network that is not there.
#[tokio::test(start_paused = true)]
async fn a_slow_program_has_an_end() {
    let az = AzureCredential::cli_with(FakeProgram::slow(Duration::from_hours(9)));
    let error = az.token(SCOPE).await.unwrap_err().to_string();
    assert_eq!(error, "the Azure CLI: no answer after 30 seconds");
}

#[tokio::test]
async fn an_app_signs_in_with_its_secret() {
    let service = FakeService::good();
    let credential = AzureCredential::environment_with(&app(), service.http());
    assert_eq!(credential.token(SCOPE).await.unwrap(), TOKEN);
    let (address, body) = service.last();
    assert!(address.contains(TENANT), "{address}");
    assert!(body.contains("client_id=my-app") && body.contains("client_secret=a-private-secret"));

    credential
        .token_of_tenant(SCOPE, OTHER_TENANT)
        .await
        .unwrap();
    assert!(service.last().0.contains(OTHER_TENANT));
    assert_eq!(service.requests.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_workload_sends_the_token_of_its_file() {
    let file = std::env::temp_dir().join(format!("azure-identity-{}", std::process::id()));
    std::fs::write(&file, "the-token-of-the-pod").unwrap();
    let environment = app().with("AZURE_FEDERATED_TOKEN_FILE", file.to_string_lossy());
    let service = FakeService::good();
    let credential = AzureCredential::workload_with(&environment, service.http());
    let token = credential.token(SCOPE).await;
    std::fs::remove_file(&file).unwrap();
    assert_eq!(token.unwrap(), TOKEN);
    let (address, body) = service.last();
    assert!(address.contains(TENANT), "{address}");
    assert!(body.contains("the-token-of-the-pod"), "{body}");
}

#[tokio::test]
async fn a_managed_identity_has_one_tenant() {
    let service = FakeService::good();
    let credential = AzureCredential::managed(Some("my-id".to_owned()), None, service.http());
    let error = credential.token_of_tenant(SCOPE, TENANT).await;
    let error = error.unwrap_err().to_string();
    assert!(error.contains("one tenant"), "{error}");
    assert!(service.requests.lock().unwrap().is_empty());
}

/// The library knows more ways to sign in than this crate.
#[tokio::test]
async fn a_credential_of_the_library_works_too() {
    let own = Arc::new(OwnCredential::default());
    let credential = AzureCredential::from_library(Arc::<OwnCredential>::clone(&own));
    for _ in 0..2 {
        assert_eq!(credential.token(SCOPE).await.unwrap(), TOKEN);
    }
    assert_eq!(own.0.load(Ordering::SeqCst), 1);
    assert!(credential.token_of_tenant(SCOPE, TENANT).await.is_err());
}

#[tokio::test]
async fn nothing_shows_a_token_or_a_secret() {
    // An answer that is no JSON as the library wants it: its own error has parts of the text.
    let broken = format!(r#"{{"accessToken": "{TOKEN}", "expires_on": "{TOKEN}"}}"#);
    let az = AzureCredential::cli_with(FakeProgram::new(true, &broken));
    let service = FakeService::new(
        StatusCode::Ok,
        format!(r#"{{"access_token": "{TOKEN}", "expires_in": "{TOKEN}"}}"#),
    );
    let app = AzureCredential::environment_with(&app(), service.http());
    let secret = AzureCredential::client_secret(TENANT, "my-app", "a-private-secret");
    let mut texts = vec![format!("{az:?} {app:?} {secret:?}")];
    for credential in [az, app] {
        let error = credential.token(SCOPE).await.unwrap_err();
        texts.push(format!("{error} {error:?}"));
    }
    for text in texts {
        assert!(!text.contains("private"), "{text}");
    }
}

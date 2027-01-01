//! Several ways to sign in.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_transport::TokenCredential as _;
use azure_core::http::StatusCode;

use super::fakes::{FakeProgram, FakeService, OTHER_TENANT, SCOPE, TENANT, TOKEN};
use crate::AzureCredential;

const HOUR: Duration = Duration::from_hours(1);

fn cli(program: &Arc<FakeProgram>) -> AzureCredential {
    AzureCredential::cli_with(Arc::<FakeProgram>::clone(program))
}

#[tokio::test]
async fn the_first_one_that_works_does_all_later_work() {
    let signed_out = FakeProgram::failing("Please run 'az login' to setup account.");
    let (signed_in, last) = (FakeProgram::signed_in(HOUR), FakeProgram::signed_in(HOUR));
    let chain = AzureCredential::chain([
        AzureCredential::environment(&Environment::empty()),
        cli(&signed_out),
        cli(&signed_in),
        cli(&last),
    ]);
    assert_eq!(chain.token(SCOPE).await.unwrap(), TOKEN);
    // Another scope needs a new token, and only the chosen one is asked.
    assert_eq!(chain.token("https://other/.default").await.unwrap(), TOKEN);
    let runs = [&signed_out, &signed_in, &last].map(|program| program.runs());
    assert_eq!(runs, [1, 2, 0]);
}

/// A managed identity has no token for a chosen tenant, so this first call finds the person. All others must be the same person.
#[tokio::test]
async fn first_calls_at_the_same_time_use_one_identity() {
    let (service, az) = (FakeService::good(), FakeProgram::signed_in(HOUR));
    let managed = AzureCredential::managed(None, None, service.http());
    let chain = AzureCredential::chain([managed, cli(&az)]);
    let (of_tenant, usual) = tokio::join!(chain.token_of_tenant(SCOPE, TENANT), chain.token(SCOPE));
    of_tenant.unwrap();
    usual.unwrap();
    assert_eq!(az.runs(), 2);
    assert_eq!(service.requests.lock().unwrap().len(), 0);
    chain.token_of_tenant(SCOPE, OTHER_TENANT).await.unwrap();
    assert_eq!(az.runs(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_first_call_that_fails_or_goes_away_stops_nobody() {
    let signed_out = FakeProgram::failing("Please run 'az login' to setup account.");
    let chain = AzureCredential::chain([cli(&signed_out)]);
    let (one, other) = tokio::join!(chain.token(SCOPE), chain.token(SCOPE));
    one.unwrap_err();
    other.unwrap_err();
    assert_eq!(signed_out.runs(), 2);

    let az = FakeProgram::signed_in(HOUR);
    let chain = AzureCredential::chain([cli(&az)]);
    // The program needs five milliseconds.
    let dropped = tokio::time::timeout(Duration::from_millis(1), chain.token(SCOPE));
    let (dropped, waiting) = tokio::join!(dropped, chain.token(SCOPE));
    dropped.unwrap_err();
    assert_eq!(waiting.unwrap(), TOKEN);
}

#[tokio::test(start_paused = true)]
async fn calls_after_the_choice_do_not_wait_for_each_other() {
    let az = FakeProgram::signed_in(HOUR);
    let chain = AzureCredential::chain([cli(&az)]);
    chain.token(SCOPE).await.unwrap();
    let start = tokio::time::Instant::now();
    let calls = tokio::join!(
        chain.token("https://one/.default"),
        chain.token("https://two/.default"),
        chain.token_of_tenant(SCOPE, TENANT),
    );
    let calls = [calls.0, calls.1, calls.2];
    assert!(calls.iter().all(Result::is_ok), "{calls:?}");
    assert_eq!(start.elapsed(), Duration::from_millis(5));
}

/// An app with an old secret must not become the person who signed in on this computer.
#[tokio::test]
async fn a_broken_app_stops_the_chain() {
    let environment = Environment::empty()
        .with("AZURE_TENANT_ID", TENANT)
        .with("AZURE_CLIENT_ID", "my-app")
        .with("AZURE_CLIENT_SECRET", "an-old-secret");
    let text = r#"{"error": "invalid_client", "error_description": "The secret is too old."}"#;
    let service = FakeService::new(StatusCode::Unauthorized, text);
    let az = FakeProgram::signed_in(HOUR);
    let app = AzureCredential::environment_with(&environment, service.http());
    let error = AzureCredential::chain([app, cli(&az)]).token(SCOPE).await;
    let error = error.unwrap_err().to_string();
    assert!(error.contains("The secret is too old."), "{error}");
    assert_eq!(az.runs(), 0);

    let with_certificate = Environment::empty()
        .with("AZURE_TENANT_ID", TENANT)
        .with("AZURE_CLIENT_ID", "my-app")
        .with("AZURE_CLIENT_CERTIFICATE_PATH", "/x.pem");
    let app = AzureCredential::environment(&with_certificate);
    let error = AzureCredential::chain([app, cli(&az)]).token(SCOPE).await;
    assert!(error.unwrap_err().to_string().contains("certificate"));
    assert_eq!(az.runs(), 0);
}

#[tokio::test]
async fn an_error_tells_each_reason() {
    let signed_out = FakeProgram::failing("Please run 'az login' to setup account.");
    let nothing = Environment::empty();
    let chain = AzureCredential::chain([
        AzureCredential::environment(&nothing),
        AzureCredential::workload_identity(&nothing),
        cli(&signed_out),
    ]);
    let error = chain.token(SCOPE).await.unwrap_err().to_string();
    for reason in [
        "the app in the environment: AZURE_CLIENT_ID is not set",
        "the workload identity: AZURE_FEDERATED_TOKEN_FILE is not set",
        "the Azure CLI: ",
        "az login",
    ] {
        assert!(error.contains(reason), "{error}");
    }
    let empty = AzureCredential::chain([]).token(SCOPE).await;
    assert!(empty.unwrap_err().to_string().contains("no way to sign in"));
}

/// A request to a service that is not there waits for a long time, so the chain looks first.
#[tokio::test]
async fn a_computer_outside_of_azure_is_known_at_once() {
    // The port was free a moment ago, so nobody takes a connection there.
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = free.local_addr().unwrap();
    let service = FakeService::good();
    let managed = AzureCredential::managed(None, Some(address), service.http());
    drop(free);
    let error = managed.token(SCOPE).await.unwrap_err().to_string();
    assert_eq!(error, "the managed identity: this is no machine in Azure");
    assert!(service.requests.lock().unwrap().is_empty());

    let az = FakeProgram::signed_in(HOUR);
    let chain = AzureCredential::chain([managed, cli(&az)]);
    assert_eq!(chain.token(SCOPE).await.unwrap(), TOKEN);
}

#[test]
fn one_variable_makes_the_usual_chain_shorter() {
    let names = |value: &str| {
        let environment = Environment::empty().with("AZURE_TOKEN_CREDENTIALS", value);
        let chain = AzureCredential::default_chain_of(&environment);
        chain.map(|chain| format!("{chain:?}").matches("AzureCredential(").count())
    };
    for (value, count) in [
        ("", 5),
        ("prod", 3),
        ("DEV", 2),
        ("AzureCliCredential", 1),
        ("ManagedIdentityCredential", 1),
    ] {
        assert_eq!(names(value).unwrap(), count, "{value}");
    }
    let error = names("production").unwrap_err();
    assert!(error.message().contains("AZURE_TOKEN_CREDENTIALS"));
}

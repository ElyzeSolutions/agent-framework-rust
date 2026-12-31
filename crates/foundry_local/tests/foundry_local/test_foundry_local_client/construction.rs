//! Settings, and what a new client has.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::telemetry::{FreshProcess, features};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatClient, ChatOptions, Environment, Settings};
use agent_framework_foundry_local::{Catalog, FoundryLocalClient, LocalService};
use agent_framework_testkit::FakeTransport;

use crate::service::{FakeService, MODEL, build, exchange, hello, lazy, of, run, send};

fn environment() -> Environment {
    Environment::empty().with("FOUNDRY_LOCAL_MODEL", MODEL)
}

fn settings(environment: Environment) -> Settings {
    Settings::new("FOUNDRY_LOCAL_").with_environment(environment)
}

#[test]
fn test_foundry_local_owns_foundry_local_feature() {
    let process = FreshProcess::start();
    exchange(&ChatOptions::default(), false).0.unwrap();
    let expected = format!("v1.{:x}", 1_u128 << features::FOUNDRY_LOCAL);
    assert_eq!(process.token(), Some(expected));
}

#[test]
fn test_foundry_local_settings_init_from_env() {
    assert_eq!(
        settings(environment()).text("model").as_deref(),
        Some(MODEL)
    );
}

#[test]
fn test_foundry_local_settings_init_with_explicit_values() {
    let given = Some("custom-model-id".to_owned());
    let model: String = settings(Environment::empty())
        .required("model", given)
        .unwrap();
    assert_eq!(model, "custom-model-id");
}

#[test]
fn test_foundry_local_settings_missing_model() {
    let service: Arc<dyn LocalService> = FakeService::running();
    let builder = FoundryLocalClient::builder().service(service);
    let error = build(builder.environment(Environment::empty())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.message().contains("Required setting 'model'"));
}

#[test]
fn test_foundry_local_settings_explicit_overrides_env() {
    let given = Some("override-model-id".to_owned());
    let model: String = settings(environment()).required("model", given).unwrap();
    assert_eq!(model, "override-model-id");
}

#[test]
fn test_foundry_local_client_init() {
    let service = FakeService::running();
    let shared: Arc<dyn LocalService> = Arc::<FakeService>::clone(&service);
    let client = build(of(&service)).unwrap();
    assert_eq!(client.model(), MODEL);
    assert_eq!(client.info().model.as_deref(), Some(MODEL));
    assert!(Arc::ptr_eq(client.local_service(), &shared));
    assert_eq!(client.service_url(), "http://localhost:5272/v1/");
}

#[test]
fn test_agent_accepts_foundry_local_client() {
    let client: Arc<dyn ChatClient> = Arc::new(build(of(&FakeService::running())).unwrap());
    let agent = ChatAgent::builder_with(Arc::clone(&client)).instructions("test agent");
    assert!(Arc::ptr_eq(agent.build().unwrap().client(), &client));
}

/// In Rust the last user of a client closes its connection.
#[test]
fn test_foundry_local_context_closes_connection_not_service() {
    let service = FakeService::running();
    let server = FakeTransport::new().otherwise(hello(false));
    let held = Arc::new(server);
    let alive = Arc::clone(&held);
    let client = build(of(&service).connect_with(|_| Ok(held))).unwrap();
    let second = client.clone();
    drop(client);
    run(send(&second, ChatOptions::default(), false)).unwrap();
    assert_eq!(Arc::strong_count(&alive), 2);
    drop(second);
    assert_eq!(Arc::strong_count(&alive), 1);
    assert_eq!(service.did("stop"), 0);
    assert_eq!(Arc::strong_count(&service), 1);
}

#[test]
fn test_foundry_local_client_init_from_env() {
    let service: Arc<dyn LocalService> = FakeService::running();
    let builder = FoundryLocalClient::builder().service(service);
    let client = build(builder.environment(environment())).unwrap();
    assert_eq!(client.model(), MODEL);
}

/// The time of the request that a client with these times sends.
fn time(timeout: Option<Duration>) -> Option<Duration> {
    let server = FakeTransport::new().otherwise(hello(false));
    let mut builder = of(&FakeService::running());
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    let own = server.clone();
    let client = build(builder.connect_with(|_| Ok(own))).unwrap();
    run(send(&client, ChatOptions::default(), false)).unwrap();
    server.sent()[0].call.idle_timeout
}

#[test]
fn test_foundry_local_client_init_with_timeout() {
    let minute = Duration::from_secs(60);
    assert_eq!(time(Some(minute)), Some(minute));
}

/// Without a time of the program, the transport keeps its own one, which is never endless.
#[test]
fn test_foundry_local_client_default_timeout() {
    assert_eq!(time(None), None);
}

#[test]
fn test_foundry_local_client_rejects_invalid_catalog_before_setup() {
    for name in ["missing", "", "2", "Public"] {
        let error = name.parse::<Catalog>().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("catalog"));
    }
    assert_eq!("public".parse::<Catalog>().unwrap(), Catalog::Public);
    assert_eq!("local".parse::<Catalog>().unwrap(), Catalog::Local);
}

/// The address is known only when the service runs.
#[test]
fn test_foundry_local_client_selects_public_catalog() {
    let service = FakeService::running();
    let address = Arc::new(Mutex::new(String::new()));
    let seen = Arc::clone(&address);
    let builder = of(&service).catalog(Catalog::Public);
    let client = build(builder.connect_with(move |url| {
        url.clone_into(&mut seen.lock().unwrap());
        Ok(FakeTransport::new())
    }));
    assert_eq!(client.unwrap().model(), MODEL);
    assert_eq!(*address.lock().unwrap(), "http://localhost:5272/v1/");
    assert!(service.log().iter().all(|line| line.starts_with("Public")));
}

#[test]
fn test_foundry_local_client_uses_openai_transport() {
    for is_streamed in crate::service::BOTH {
        let server = FakeTransport::new().reply(hello(is_streamed));
        let answer = run(async {
            let client = lazy(&FakeService::running(), &server).await;
            send(&client, ChatOptions::default(), is_streamed).await
        });
        assert_eq!(answer.unwrap().text(), "Hello");
        assert_eq!(server.paths(), ["POST chat/completions"]);
        let body = &server.bodies()[0];
        assert_eq!(
            (&body["model"], &body["stream"]),
            (&MODEL.into(), &is_streamed.into())
        );
    }
}

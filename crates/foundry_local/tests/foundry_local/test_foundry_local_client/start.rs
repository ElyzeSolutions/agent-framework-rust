//! The service of the process: who starts it, and who stops it again.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::Result;
use agent_framework_foundry_local::{Catalog, FoundryLocalClientBuilder, LocalService};
use agent_framework_testkit::FakeTransport;
use agent_framework_transport::{TransportError, TransportErrorKind};

use crate::service::{FakeService, URL, build, builder, of, refused, run};

/// A builder that makes its service itself, and how often it did.
fn opening(service: Arc<FakeService>) -> (FoundryLocalClientBuilder, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    let open = async move || {
        seen.fetch_add(1, Ordering::SeqCst);
        let service: Arc<dyn LocalService> = service;
        Ok(service)
    };
    (builder().open_service(open), count)
}

#[test]
fn test_foundry_local_client_initializes_singleton() {
    let service = FakeService::running();
    let shared: Arc<dyn LocalService> = Arc::<FakeService>::clone(&service);
    let (builder, count) = opening(service);
    let client = build(builder).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(Arc::ptr_eq(client.local_service(), &shared));
}

/// The settings are in the function that makes the service.
#[test]
fn test_foundry_local_client_accepts_configuration() {
    let configured = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&configured);
    let open = move || async move {
        seen.lock().unwrap().push(("my-app", "my-models"));
        let service: Arc<dyn LocalService> = FakeService::running();
        Ok(service)
    };
    build(builder().open_service(open)).unwrap();
    assert_eq!(*configured.lock().unwrap(), [("my-app", "my-models")]);
}

#[test]
fn test_foundry_local_client_reuses_singleton() {
    let service = FakeService::running();
    let first = build(of(&service)).unwrap();
    let second = build(of(&service)).unwrap();
    assert!(Arc::ptr_eq(first.local_service(), second.local_service()));
    assert_eq!(service.did("start"), 0);
}

/// The first client holds the service while it loads the model. When it fails, the service is gone before the next client begins.
#[test]
fn test_foundry_local_client_serializes_concurrent_setup() {
    for first_fails in [false, true] {
        run(async {
            let service = FakeService::stopped(Some(&[URL]));
            let gate = service.public.hold();
            let first = tokio::spawn({
                let builder = of(&service);
                let builder = builder.connect_with(move |_| {
                    if first_fails {
                        let kind = TransportErrorKind::Other;
                        return Err(TransportError::new(kind, "the setup failed"));
                    }
                    Ok(FakeTransport::new())
                });
                builder.build()
            });
            gate.entered.notified().await;
            let second = tokio::spawn(of(&service).prepare_on_request().build());
            tokio::task::yield_now().await;
            assert!(!second.is_finished());
            // The second client has not even looked for the service.
            assert_eq!(service.log().len(), 3);
            gate.open.notify_one();
            let first = first.await.unwrap();
            assert_eq!(first.is_err(), first_fails);
            assert!(second.await.unwrap().is_ok());
            let expected = if first_fails { (2, 1) } else { (1, 0) };
            assert_eq!((service.did("start"), service.did("stop")), expected);
            if first_fails {
                assert_eq!(service.log()[3], "stop");
            }
        });
    }
}

#[test]
fn test_foundry_local_client_rejects_configuration_for_existing_manager() {
    let (own, count) = opening(FakeService::running());
    let text = refused(own.service(FakeService::running()));
    assert!(text.contains("already initialized"));
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[test]
fn test_foundry_local_client_bootstrap_false_requires_manager() {
    let (own, count) = opening(FakeService::running());
    let text = refused(own.without_start());
    assert!(text.contains("requires an initialized service"));
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

#[test]
fn test_foundry_local_client_bootstrap_false_requires_service() {
    let service = FakeService::stopped(Some(&[URL]));
    let text = refused(of(&service).without_start());
    assert!(text.contains("must not start it"));
    assert_eq!(service.did("start"), 0);
}

#[test]
fn test_foundry_local_client_bootstrap_false_reuses_service() {
    let service = FakeService::running();
    build(of(&service).without_start()).unwrap();
    assert_eq!(service.did("start"), 0);
}

#[test]
fn test_foundry_local_client_starts_web_service() {
    let service = FakeService::stopped(Some(&["http://127.0.0.1:4321/"]));
    let client = build(of(&service)).unwrap();
    assert_eq!(service.did("start"), 1);
    assert_eq!(client.service_url(), "http://127.0.0.1:4321/v1/");
}

#[test]
fn test_foundry_local_client_requires_bound_url() {
    let service = FakeService::stopped(Some(&[]));
    assert!(refused(of(&service)).contains("bound URL"));
}

#[test]
fn test_foundry_local_client_rolls_back_service_started_on_existing_manager() {
    for catalog in [Catalog::Public, Catalog::Local] {
        for stage in ["lookup", "download", "load", "http"] {
            for is_running in [false, true] {
                let service = if is_running {
                    FakeService::running()
                } else {
                    FakeService::stopped(Some(&[URL]))
                };
                *service.fails_at.lock().unwrap() = Some(stage);
                service.of_catalog(catalog).fail_at(Some(stage));
                let connect = move |_: &str| -> Result<FakeTransport, TransportError> {
                    let kind = TransportErrorKind::Other;
                    Err(TransportError::new(kind, "no connection"))
                };
                refused(of(&service).catalog(catalog).connect_with(connect));
                let expected = usize::from(!is_running);
                assert_eq!(service.did("start"), expected);
                assert_eq!(service.did("stop"), expected);
            }
        }
    }
}

#[test]
fn test_foundry_local_client_does_not_hide_sdk_failure() {
    let service = FakeService::running();
    *service.fails_at.lock().unwrap() = Some("catalog");
    assert!(refused(of(&service)).contains("catalog unavailable"));
    assert_eq!(service.did("stop"), 0);
}

/// The new service has no other user, so it ends with the failed client.
#[test]
fn test_foundry_local_client_closes_new_manager_on_failure() {
    let service = FakeService::running();
    *service.fails_at.lock().unwrap() = Some("lookup");
    let alive = Arc::downgrade(&service);
    let text = refused(opening(service).0);
    assert!(text.contains("not found in Foundry Local"));
    assert_eq!(alive.strong_count(), 0);
}

#[test]
fn test_foundry_local_client_keeps_new_manager_on_success() {
    let service = FakeService::running();
    let alive = Arc::downgrade(&service);
    let client = build(opening(service).0).unwrap();
    assert_eq!(alive.strong_count(), 1);
    drop(client);
    assert_eq!(alive.strong_count(), 0);
}

#[test]
fn test_foundry_local_client_does_not_hide_web_service_failure() {
    let service = FakeService::stopped(None);
    assert!(refused(of(&service)).contains("service unavailable"));
    assert_eq!(service.did("stop"), 0);
}

//! The connection to the state store of the service, which all requests share.

use std::sync::Arc;

use agent_framework_core::{BoxFuture, Session};
use agent_framework_foundry_hosting::{
    FoundrySessions, HttpStateStores, LocalStateStores, SessionStores, StateStores,
};
use agent_framework_testkit::{FakeTransport, HttpReply, in_time};
use agent_framework_transport::{Transport, TransportError, TransportRequest, TransportResponse};
use http::{Method, StatusCode};
use serde_json::json;
use tokio::sync::Semaphore;

use super::sessions::key;
use crate::request::call;

/// A service with stores that are all there and have nothing in them.
fn service() -> FakeTransport {
    FakeTransport::new().otherwise(HttpReply::decide(|request| {
        if request.path.contains("/items/") && request.method == Method::GET {
            return HttpReply::status(StatusCode::NOT_FOUND, "");
        }
        HttpReply::json(&json!({"id": "x", "etag": "etag-1"}))
    }))
}

/// How often somebody asked for the stores themselves.
fn lookups(service: &FakeTransport) -> usize {
    let paths = service.paths();
    paths.iter().filter(|path| !path.contains("/items")).count()
}

#[tokio::test]
async fn test_agent_session_provider_reuses_hosted_store_client_across_requests() {
    let service = service();
    let stores = HttpStateStores::new(Arc::new(service.clone()));
    let sessions = FoundrySessions::new(Arc::new(stores));
    for id in ["call-1", "call-2"] {
        let store = sessions.for_request(None, &call(id));
        assert!(store.load(&key("session")).await.unwrap().is_none());
        store.save(&key("session"), &Session::new()).await.unwrap();
    }
    assert_eq!(lookups(&service), 1);
    let calls: Vec<_> = service
        .sent()
        .iter()
        .map(|request| request.headers["x-agent-foundry-call-id"].clone())
        .collect();
    assert_eq!(calls, ["call-1", "call-1", "call-1", "call-2", "call-2"]);
}

#[tokio::test]
async fn test_agent_session_provider_opens_local_store_per_operation() {
    let folder = tempfile::tempdir().unwrap();
    let sessions = FoundrySessions::new(Arc::new(LocalStateStores::new(folder.path())));
    let store = sessions.for_request(None, &call("call"));
    assert!(store.load(&key("session")).await.unwrap().is_none());
    // Nothing stays open: the store works again after somebody deleted its file.
    for file in std::fs::read_dir(folder.path()).unwrap() {
        std::fs::remove_file(file.unwrap().path()).unwrap();
    }
    store.save(&key("session"), &Session::new()).await.unwrap();
    assert!(store.load(&key("session")).await.unwrap().is_some());
}

/// Answers when the test allows it.
struct Slow {
    inner: FakeTransport,
    gate: Arc<Semaphore>,
}

impl Transport for Slow {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            let answer = self.inner.send(request).await;
            self.gate.acquire().await.unwrap().forget();
            answer
        })
    }
}

fn slow(service: &FakeTransport) -> (HttpStateStores, Arc<Semaphore>) {
    let gate = Arc::new(Semaphore::new(0));
    let slow = Slow {
        inner: service.clone(),
        gate: Arc::clone(&gate),
    };
    (HttpStateStores::new(Arc::new(slow)), gate)
}

#[tokio::test]
async fn test_store_cache_resolves_concurrent_requests_once() {
    let service = service();
    let (stores, gate) = slow(&service);
    let open = || stores.open("sessions", None);
    let release = async {
        tokio::task::yield_now().await;
        gate.add_permits(1);
    };
    let (one, two, three, ()) =
        in_time(async { tokio::join!(open(), open(), open(), release) }).await;
    assert!(one.is_ok() && two.is_ok() && three.is_ok());
    assert_eq!(service.sent().len(), 1);
}

#[tokio::test]
async fn test_store_cache_retries_after_failed_resolution() {
    let service = FakeTransport::new()
        .reply(HttpReply::status(
            StatusCode::FORBIDDEN,
            "metadata unavailable",
        ))
        .otherwise(HttpReply::json(&json!({"id": "x"})));
    let stores = HttpStateStores::new(Arc::new(service.clone()));
    let error = stores.open("sessions", None).await.err().unwrap();
    assert!(!error.to_string().contains("metadata"));
    assert!(stores.open("sessions", None).await.is_ok());
    assert!(stores.open("sessions", None).await.is_ok());
    assert_eq!(service.sent().len(), 2);
}

#[tokio::test]
async fn test_store_cache_waiter_cancellation_keeps_shared_resolution() {
    let service = service();
    let (stores, gate) = slow(&service);
    let task = |stores: HttpStateStores| {
        tokio::spawn(async move { stores.open("sessions", None).await.is_ok() })
    };
    let (gone, survivor) = (task(stores.clone()), task(stores.clone()));
    tokio::task::yield_now().await;
    gone.abort();
    assert!(gone.await.unwrap_err().is_cancelled());
    gate.add_permits(1);
    assert!(in_time(survivor).await.unwrap());
    let sent = service.sent().len();
    assert!(stores.open("sessions", None).await.is_ok());
    assert_eq!(service.sent().len(), sent);
}

#[tokio::test]
async fn test_store_cache_uses_operation_scoped_store_after_capacity() {
    let service = service();
    let stores = HttpStateStores::new(Arc::new(service.clone()));
    for number in 0..257 {
        let name = format!("store-{number}");
        assert!(stores.open(&name, None).await.is_ok());
    }
    // The memory has the last 256 names. The other one still works, with one more request.
    assert!(stores.open("store-256", None).await.is_ok());
    assert_eq!(service.sent().len(), 257);
    assert!(stores.open("store-0", None).await.is_ok());
    assert_eq!(service.sent().len(), 258);
}

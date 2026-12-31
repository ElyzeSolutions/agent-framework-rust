use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use agent_framework_cohere::{
    CohereEmbeddingClient, CredentialError, TokenCredential, blocking_token, token_from,
};
use agent_framework_core::types::ErrorKind;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

use crate::service::{Service, answer, embed, foundry, in_time};

type Token = Result<String, CredentialError>;

fn client(service: &Service, credential: impl TokenCredential + 'static) -> CohereEmbeddingClient {
    let own = service.clone();
    let builder = foundry().resource("r").api_key("unused");
    let builder = builder.credential(credential);
    builder.connect_with(|_| Ok(own)).build().unwrap()
}

/// Counts how often somebody asked for a token.
fn counted(token: fn() -> Token) -> (impl TokenCredential, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    let credential = token_from(move || {
        seen.fetch_add(1, Ordering::Relaxed);
        async move { token() }
    });
    (credential, count)
}

fn check(service: &Service) {
    let requests = service.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].headers["authorization"], "Bearer entra-token");
}

#[tokio::test]
async fn test_foundry_sync_token_provider_runs_off_event_loop_and_takes_precedence() {
    let threads = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&threads);
    let credential = blocking_token(move || {
        seen.lock().unwrap().push(thread::current().id());
        Ok("entra-token".to_owned())
    });
    let service = Service::good();
    embed(&client(&service, credential), "hello").await.unwrap();
    check(&service);
    let threads = threads.lock().unwrap();
    assert_eq!(threads.len(), 1);
    assert_ne!(threads[0], thread::current().id());
}

/// A credential whose first call waits until somebody lets it go.
struct Slow {
    client: CohereEmbeddingClient,
    calls: Arc<AtomicUsize>,
    release: mpsc::Sender<()>,
}

impl Slow {
    fn new() -> Self {
        let (release, released) = mpsc::channel();
        let released = Mutex::new(released);
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let credential = blocking_token(move || {
            if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                let limit = Duration::from_secs(5);
                released.lock().unwrap().recv_timeout(limit)?;
            }
            Ok("entra-token".to_owned())
        });
        Self {
            client: client(&Service::good(), credential),
            calls,
            release,
        }
    }

    fn start(&self) -> JoinHandle<bool> {
        let client = self.client.clone();
        tokio::spawn(async move { embed(&client, "hello").await.is_ok() })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    /// Starts a request and waits until its call runs.
    async fn started(&self) -> JoinHandle<bool> {
        let request = self.start();
        let runs = async {
            while self.calls() == 0 {
                sleep(Duration::from_millis(1)).await;
            }
        };
        in_time(runs).await;
        request
    }
}

#[tokio::test]
async fn test_cancelled_request_does_not_overlap_sync_token_provider_calls() {
    let slow = Slow::new();
    let first = slow.started().await;
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());

    let second = slow.start();
    sleep(Duration::from_millis(200)).await;
    assert_eq!(slow.calls(), 1, "the first call still runs");
    slow.release.send(()).unwrap();
    assert!(in_time(second).await.unwrap());
    assert_eq!(slow.calls(), 2);
}

#[tokio::test]
async fn test_cancelled_queued_request_does_not_call_sync_token_provider() {
    let slow = Slow::new();
    let first = slow.started().await;
    let mut second = slow.start();
    let waited = timeout(Duration::from_millis(200), &mut second).await;
    assert!(waited.is_err());
    second.abort();
    assert!(second.await.unwrap_err().is_cancelled());
    slow.release.send(()).unwrap();
    assert!(in_time(first).await.unwrap());
    sleep(Duration::from_millis(200)).await;
    assert_eq!(slow.calls(), 1);
}

#[tokio::test]
async fn test_foundry_async_token_provider() {
    let service = Service::good();
    let (credential, count) = counted(|| Ok("entra-token".to_owned()));
    embed(&client(&service, credential), "hello").await.unwrap();
    assert_eq!(count.load(Ordering::Relaxed), 1);
    check(&service);
}

#[tokio::test]
async fn test_foundry_token_provider_failure_does_not_send_request() {
    let service = Service::good();
    let (credential, _) = counted(|| Err("token acquisition failed".into()));
    let error = embed(&client(&service, credential), "hello").await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(
        error.message().contains("token acquisition failed"),
        "{error}"
    );
    assert!(service.requests().is_empty());
}

/// The mistake is found before there is a client, so no token can go out.
#[test]
fn test_foundry_token_provider_rejects_http() {
    let (credential, count) = counted(|| Ok("entra-token".to_owned()));
    let builder = foundry().base_url("http://example.test");
    let error = builder.credential(credential).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("requires an HTTPS endpoint"));
    assert_eq!(count.load(Ordering::Relaxed), 0);
}

/// The client goes to no other address. So the token cannot either.
#[tokio::test]
async fn test_foundry_token_is_not_sent_on_cross_origin_redirect() {
    let service = Service::new(|_| {
        let mut redirect = answer(307, &serde_json::Value::Null);
        let other = "https://other.example/v2/embed".parse().unwrap();
        redirect.headers.insert("location", other);
        redirect
    });
    let (credential, count) = counted(|| Ok("entra-token".to_owned()));
    let error = embed(&client(&service, credential), "hello").await;
    assert!(error.unwrap_err().message().contains("status 307"));
    check(&service);
    assert_eq!(count.load(Ordering::Relaxed), 1);
}

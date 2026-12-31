//! One screen in front of agent servers. The servers are in the test, so nothing goes to the network.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::{BoxFuture, Environment};
use agent_framework_devui::access::SignIn;
use agent_framework_devui::{Backend, Gather, GatherServer};
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_transport::{
    Body, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use axum::Router;
use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use http::{HeaderMap, Request, StatusCode};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tower_service::Service as _;

use crate::site::{Reply, request, send};

/// The server with the screen.
pub struct Front {
    pub router: Router,
    pub server: GatherServer,
}

impl Front {
    /// A server without a token.
    pub fn new(gather: Gather) -> Self {
        let gather = gather
            .environment(Environment::empty())
            .sign_in(SignIn::Off);
        let server = gather.build().unwrap();
        Self {
            router: server.router(),
            server,
        }
    }

    /// The same with one agent server, which has the name `test-backend`.
    pub fn with(transport: impl Transport + 'static) -> Self {
        let backend = Backend::with_transport("test-backend", transport).unwrap();
        Self::new(Gather::new().backend(backend))
    }

    pub async fn send(&self, request: Request<axum::body::Body>) -> Reply {
        send(&self.router, request).await
    }

    pub async fn get(&self, path: &str) -> Reply {
        let request = request("GET", path).body(axum::body::Body::empty());
        self.send(request.unwrap()).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Reply {
        let request = request("POST", path).header("content-type", "application/json");
        self.send(request.body(body.to_string().into()).unwrap())
            .await
    }
}

/// An agent server that says yes to each request.
pub fn agreeing() -> FakeTransport {
    FakeTransport::new().otherwise(HttpReply::json(&json!({ "ok": true })))
}

/// The way to a server that is in this test.
pub struct Near(pub Router);

impl Transport for Near {
    fn send(
        &self,
        asked: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let mut router = self.0.clone();
        Box::pin(async move {
            let request = request(asked.method.as_str(), &format!("/{}", asked.path));
            let mut request = request.body(axum::body::Body::from(asked.body)).unwrap();
            for (name, value) in &asked.headers {
                request.headers_mut().append(name.clone(), value.clone());
            }
            let answer = router.call(request).await.unwrap();
            let (parts, body) = answer.into_parts();
            let body = body.into_data_stream().map(|part| Ok(part.unwrap()));
            let body = Body::stream(body);
            Ok(TransportResponse::new(parts.status, parts.headers, body))
        })
    }
}

/// An agent server whose answers have the id that the request names.
#[derive(Clone, Default)]
pub struct AgentServer {
    sent: Arc<Mutex<Vec<TransportRequest>>>,
    open: Arc<AtomicUsize>,
    /// Without a permit an answer waits after its first part.
    pub gate: Option<Arc<Semaphore>>,
    /// The connection breaks after the first part.
    pub breaks: bool,
    /// The length of an answer without a stream.
    pub length: usize,
}

/// Counts an answer until somebody drops it.
struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl AgentServer {
    /// Each answer waits after its first part.
    pub fn waiting() -> Self {
        Self {
            gate: Some(Arc::new(Semaphore::new(0))),
            ..Self::default()
        }
    }

    /// Lets one answer go on.
    pub fn go_on(&self) {
        self.gate.as_ref().unwrap().add_permits(1);
    }

    /// The answers that somebody still reads.
    pub fn open(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }

    pub fn sent(&self) -> Vec<TransportRequest> {
        self.sent.lock().unwrap().clone()
    }

    /// The trace that the request for this response named.
    pub fn trace_id(&self, response_id: &str) -> String {
        let sent = self.sent();
        let mut sent = sent
            .iter()
            .filter(|request| id_of(&request.body) == response_id);
        let parent = sent.next().unwrap().headers["traceparent"]
            .to_str()
            .unwrap();
        parent.split('-').nth(1).unwrap().to_owned()
    }
}

fn id_of(body: &[u8]) -> String {
    let order: Value = serde_json::from_slice(body).unwrap();
    let id = order["metadata"]["test_response_id"].as_str();
    id.unwrap_or("resp_integration").to_owned()
}

impl Transport for AgentServer {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let id = id_of(&request.body);
        let order: Value = serde_json::from_slice(&request.body).unwrap();
        let (kind, first, rest) = if order["stream"] == true {
            let event = json!({ "type": "response.created", "response": { "id": id } });
            (
                "text/event-stream",
                format!("data: {event}\n\n"),
                "data: [DONE]\n\n".to_owned(),
            )
        } else {
            let output = "x".repeat(self.length);
            (
                "application/json",
                format!("{{\"id\":\"{id}\",\n"),
                format!("\"output\":\"{output}\"}}"),
            )
        };
        self.sent.lock().unwrap().push(request);
        self.open.fetch_add(1, Ordering::SeqCst);
        let open = Open(Arc::clone(&self.open));
        let (gate, breaks) = (self.gate.clone(), self.breaks);
        let rest = async move {
            let _open = open;
            if let Some(gate) = gate {
                gate.acquire().await.unwrap().forget();
            }
            if breaks {
                let kind = TransportErrorKind::Interrupted;
                return Err(TransportError::new(kind, "the server went away"));
            }
            Ok(Bytes::from(rest))
        };
        let first = std::future::ready(Ok(Bytes::from(first)));
        let body = Body::stream(stream::once(first).chain(stream::once(rest)));
        let headers = HeaderMap::from_iter([(http::header::CONTENT_TYPE, kind.parse().unwrap())]);
        Box::pin(std::future::ready(Ok(TransportResponse::new(
            StatusCode::OK,
            headers,
            body,
        ))))
    }
}

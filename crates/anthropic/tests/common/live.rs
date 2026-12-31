//! A service whose answers the test sends piece by piece.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_core::ChatStream;
use agent_framework_core::types::{ChatResponseUpdate, Content};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse,
};
use bytes::Bytes;
use futures_util::StreamExt as _;
use http::{HeaderMap, StatusCode};
use serde_json::Value;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::requests::events_text;

/// The side of the test.
pub struct Live(UnboundedSender<Result<Bytes, TransportError>>);

impl Live {
    pub fn push(&self, events: &[Value]) {
        self.0.send(Ok(events_text(events).into())).unwrap();
    }

    /// The connection breaks after what is out already.
    pub fn fail(&self) {
        let error = TransportError::new(TransportErrorKind::Other, "peer stream failed");
        self.0.send(Err(error)).unwrap();
    }

    /// Nobody reads the answer any more.
    pub fn is_dropped(&self) -> bool {
        self.0.is_closed()
    }
}

/// Gives each request the next answer.
#[derive(Clone)]
pub struct LiveService(Arc<Mutex<VecDeque<Body>>>);

impl LiveService {
    /// A service with this many answers, and the side of the test for each one.
    pub fn new<const N: usize>() -> (Self, [Live; N]) {
        let mut bodies = VecDeque::new();
        let sides = std::array::from_fn(|_| {
            let (sender, mut receiver) = unbounded_channel();
            let parts = futures_util::stream::poll_fn(move |cx| receiver.poll_recv(cx));
            bodies.push_back(Body::stream(parts));
            Live(sender)
        });
        (Self(Arc::new(Mutex::new(bodies))), sides)
    }
}

impl Transport for LiveService {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let body = self.0.lock().unwrap().pop_front().expect("an answer");
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), body);
        Box::pin(async { Ok(answer) })
    }
}

/// The next updates of a stream.
pub async fn next(stream: &mut ChatStream, count: usize) -> Vec<ChatResponseUpdate> {
    let mut updates = Vec::new();
    while updates.len() < count {
        updates.push(stream.next().await.expect("an update").unwrap());
    }
    updates
}

pub fn contents(updates: &[ChatResponseUpdate]) -> Vec<Content> {
    let contents = updates.iter().flat_map(|update| &update.contents);
    contents.cloned().collect()
}

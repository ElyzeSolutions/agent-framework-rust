//! A service that is not there: it writes down each request and gives prepared answers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_copilotstudio::{CopilotClient, CopilotStudioAgent};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use bytes::Bytes;
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

type Parts = Vec<Result<Bytes, TransportError>>;

/// Each request takes the next answer.
#[derive(Clone, Default)]
pub struct Service {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    answers: Arc<Mutex<VecDeque<(StatusCode, Parts)>>>,
}

impl Service {
    /// Adds an answer with these activities.
    pub fn then(self, activities: &[Value]) -> Self {
        self.then_text(StatusCode::OK, &events(activities))
    }

    /// Adds an answer with this text.
    pub fn then_text(self, status: StatusCode, text: &str) -> Self {
        self.then_parts(status, vec![Ok(Bytes::from(text.to_owned()))])
    }

    /// Adds an answer that arrives in parts.
    pub fn then_parts(self, status: StatusCode, parts: Parts) -> Self {
        self.answers.lock().unwrap().push_back((status, parts));
        self
    }

    pub fn agent(&self) -> CopilotStudioAgent {
        self.agent_with(|client| client)
    }

    pub fn agent_with(
        &self,
        change: impl FnOnce(CopilotClient) -> CopilotClient,
    ) -> CopilotStudioAgent {
        let client = change(CopilotClient::new(self.clone()));
        let builder = CopilotStudioAgent::builder().id("agent-1").client(client);
        builder.build().unwrap()
    }

    /// The path without the query, and the body of each request.
    pub fn requests(&self) -> Vec<(String, Value)> {
        let read = |request: &TransportRequest| {
            let path = request.path.split('?').next().unwrap().to_owned();
            (path, serde_json::from_slice(&request.body).unwrap())
        };
        self.seen.lock().unwrap().iter().map(read).collect()
    }

    pub fn raw_requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }
}

impl Transport for Service {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.seen.lock().unwrap().push(request);
        let next = self.answers.lock().unwrap().pop_front();
        let (status, parts) = next.expect("no answer for this request");
        let body = Body::stream(futures_util::stream::iter(parts));
        Box::pin(async move { Ok(TransportResponse::new(status, HeaderMap::new(), body)) })
    }
}

/// The text of a stream with these activities.
pub fn events(activities: &[Value]) -> String {
    let event = |activity: &Value| format!("event: activity\ndata: {activity}\n\n");
    activities.iter().map(event).collect()
}

/// The answer to the start of a conversation.
pub fn started(conversation: &str) -> Value {
    json!({ "type": "event", "conversation": { "id": conversation } })
}

/// A whole message (`message`) or a part of a text (`typing`).
pub fn activity(kind: &str, text: &str, id: &str) -> Value {
    json!({ "type": kind, "text": text, "id": id, "from": { "name": "Test Bot" } })
}

/// The question of a request.
pub fn question(body: &Value) -> &str {
    body["activity"]["text"].as_str().unwrap_or_default()
}

//! A service with prepared answers for a whole run.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::answers;
use crate::requests::{builder, list};

/// A service that gives these answers, one for each request, in the form that the request wants.
#[derive(Clone, Default)]
pub(super) struct Script {
    answers: Arc<Mutex<VecDeque<Value>>>,
    seen: Arc<Mutex<Vec<TransportRequest>>>,
}

impl Script {
    pub(super) fn new(answers: impl IntoIterator<Item = Value>) -> Self {
        Self {
            answers: Arc::new(Mutex::new(answers.into_iter().collect())),
            seen: Arc::default(),
        }
    }

    pub(super) fn client(&self) -> OpenAiChatClient {
        let builder = builder().model("test-model").transport(self.clone());
        builder.build().unwrap()
    }

    pub(super) fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    /// The body of each request.
    pub(super) fn bodies(&self) -> Vec<Value> {
        let requests = self.requests();
        let bodies = requests.iter();
        bodies
            .map(|request| serde_json::from_slice(&request.body).unwrap())
            .collect()
    }
}

/// The same answer as events: each item starts, gets its text, and ends.
fn events(answer: &Value) -> String {
    let mut events = Vec::new();
    let mut start = answer.clone();
    answers::set(&mut start, json!({"status": "in_progress", "output": []}));
    events.push(json!({"type": "response.created", "response": start}));
    for (index, item) in list(&answer["output"]).iter().enumerate() {
        let mut event = |kind: &str, fields: Value| {
            let mut event = json!({"type": kind, "output_index": index});
            answers::set(&mut event, fields);
            events.push(event);
        };
        event("response.output_item.added", json!({"item": item}));
        if item["type"] == "function_call" {
            let fields = json!({"item_id": item["id"], "delta": item["arguments"]});
            event("response.function_call_arguments.delta", fields);
        }
        if item["type"] == "message" {
            let text = &item["content"][0]["text"];
            let fields = json!({"item_id": item["id"], "content_index": 0, "delta": text});
            event("response.output_text.delta", fields);
        }
        event("response.output_item.done", json!({"item": item}));
    }
    events.push(json!({"type": "response.completed", "response": answer}));
    answers::body(&events)
}

impl Transport for Script {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let answer = self.answers.lock().unwrap().pop_front();
        let answer = answer.expect("the script has an answer for each request");
        let text = if request.call.streamed {
            events(&answer)
        } else {
            answer.to_string()
        };
        self.seen.lock().unwrap().push(request);
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), Body::full(text));
        Box::pin(async { Ok(answer) })
    }
}

/// An answer with this id and this output.
pub(super) fn reply(id: &str, output: Value) -> Value {
    answers::with(json!({"id": id, "output": output}))
}

pub(super) fn says(text: &str) -> Value {
    json!({
        "type": "message",
        "id": "msg_done",
        "role": "assistant",
        "status": "completed",
        "content": [{"type": "output_text", "text": text, "annotations": [], "logprobs": []}],
    })
}

//! Agents of a project without a service.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::Message;
use agent_framework_core::{ChatOptions, ChatRequest, Environment, Tool};
use agent_framework_foundry::{
    FoundryAgent, FoundryAgentClient, FoundryAgentClientBuilder, FoundryProject,
};
use agent_framework_testkit::tool;
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::answers::with;
use crate::foundry::given;
use crate::requests::Service;

pub fn builder() -> FoundryAgentClientBuilder {
    FoundryAgentClient::builder().environment(Environment::empty())
}

/// A client for the agent `test-agent` of a project of the program.
pub fn named(service: &Service) -> FoundryAgentClientBuilder {
    builder().project(given(service)).agent_name("test-agent")
}

pub fn agent_client(service: &Service) -> FoundryAgentClient {
    named(service).build().unwrap()
}

pub fn agent_of(service: &Service) -> FoundryAgent {
    agent_client(service).as_agent(|agent| agent).unwrap()
}

/// The body that this client writes for one message with these options.
pub fn body_with(client: &FoundryAgentClient, options: ChatOptions) -> Value {
    let request = ChatRequest::new(vec![Message::user("hi")], options);
    client.prepare(&request).unwrap().to_json().unwrap()
}

/// The body without the parts that each request has.
pub fn rest_of(mut body: Value) -> Value {
    let fields = body.as_object_mut().unwrap();
    for key in ["input", "stream", "store"] {
        fields.remove(key);
    }
    body
}

/// How the body names the agent.
pub fn reference() -> Value {
    json!({"name": "test-agent", "type": "agent_reference"})
}

pub fn function() -> Tool {
    tool("my_func", &[], |_| "ok".to_owned())
}

/// An answer with a text and these fields.
pub fn answered(text: &str, fields: Value) -> Value {
    let part = json!({"type": "output_text", "text": text, "annotations": []});
    let message = json!({"type": "message", "id": "m", "role": "assistant", "content": [part]});
    let mut answer = with(json!({"output": [message]}));
    let fields = fields.as_object().unwrap().clone();
    answer.as_object_mut().unwrap().extend(fields);
    answer
}

/// A service that gives this answer.
pub fn answers(answer: &Value) -> Service {
    Service::with(StatusCode::OK, answer)
}

/// A service that gives one answer after the other. A streamed request gets the answer as events.
#[derive(Clone, Default)]
pub struct Script {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    answers: Arc<Mutex<VecDeque<Value>>>,
}

impl Script {
    pub fn new(answers: impl IntoIterator<Item = Value>) -> Self {
        Self {
            seen: Arc::default(),
            answers: Arc::new(Mutex::new(answers.into_iter().collect())),
        }
    }

    /// The agent `test-agent` at this service.
    pub fn agent(&self) -> FoundryAgent {
        self.client().as_agent(|agent| agent).unwrap()
    }

    pub fn client(&self) -> FoundryAgentClient {
        let client = builder().project(self.project()).agent_name("test-agent");
        client.build().unwrap()
    }

    pub fn project(&self) -> FoundryProject {
        FoundryProject::from_transport(self.clone())
    }

    pub fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    pub fn bodies(&self) -> Vec<Value> {
        let requests = self.requests();
        let bodies = requests
            .iter()
            .map(|it| serde_json::from_slice(&it.body).unwrap());
        bodies.collect()
    }
}

/// The events of an answer: its start with all fields but the output, each item, and its end.
fn events_of(answer: &Value) -> String {
    let mut start = answer.clone();
    start["output"] = json!([]);
    let mut events = vec![json!({"type": "response.created", "response": start})];
    let items = answer["output"].as_array().into_iter().flatten();
    for (index, item) in items.enumerate() {
        for kind in ["added", "done"] {
            let kind = format!("response.output_item.{kind}");
            events.push(json!({"type": kind, "output_index": index, "item": item}));
        }
    }
    let mut end = answer.clone();
    // Only the first event says which hosted agent it is, so a reader that waits for the end fails the test.
    end.as_object_mut().unwrap().remove("agent_session_id");
    events.push(json!({"type": "response.completed", "response": end}));
    crate::answers::body(&events)
}

impl Transport for Script {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let answer = self.answers.lock().unwrap().pop_front();
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let answer = answer.unwrap_or_else(|| panic!("one more request than answers: {body}"));
        self.seen.lock().unwrap().push(request);
        let text = if body["stream"] == true {
            events_of(&answer)
        } else {
            answer.to_string()
        };
        let body = Body::full(text);
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), body);
        Box::pin(async { Ok(answer) })
    }
}

/// An answer that calls the function `my_func`.
pub fn calls_function(fields: Value) -> Value {
    let mut answer = answered("", fields);
    answer["output"] = json!([{
        "type": "function_call",
        "id": "fc_1",
        "call_id": "call_1",
        "name": "my_func",
        "arguments": "{}",
    }]);
    answer
}

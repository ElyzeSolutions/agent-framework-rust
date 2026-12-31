//! A service of a model that calls the tools of a toolbox, and that checks the history as the real one does.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_transport::TransportRequest;
use http::StatusCode;
use serde_json::{Value, json};

use super::servers::PROTECTED;

/// What the service does with the request that only gives the results back.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Settles {
    Quietly,
    /// It answers with the status 500.
    Fails,
    /// It calls one more tool.
    Calls,
}

/// The service. A clone is the same one.
#[derive(Clone)]
pub(super) struct Model {
    transport: FakeTransport,
    state: Arc<Mutex<State>>,
}

struct State {
    names: Vec<String>,
    settles: Settles,
    count: usize,
    /// The history of each stored answer.
    chains: BTreeMap<String, Vec<Value>>,
    errors: Vec<String>,
}

impl Model {
    /// It calls these tools in its first answer.
    pub(super) fn new(names: &[&str]) -> Self {
        Self::with(names, Settles::Quietly)
    }

    pub(super) fn with(names: &[&str], settles: Settles) -> Self {
        let state = Arc::new(Mutex::new(State {
            names: names.iter().map(|&name| name.to_owned()).collect(),
            settles,
            count: 0,
            chains: BTreeMap::new(),
            errors: Vec::new(),
        }));
        let shared = Arc::clone(&state);
        let answer = move |request: &TransportRequest| {
            let body = serde_json::from_slice(&request.body).unwrap();
            shared.lock().unwrap().answer(&body)
        };
        Self {
            transport: FakeTransport::new().otherwise(HttpReply::decide(answer)),
            state,
        }
    }

    pub(super) fn client(&self) -> OpenAiChatClient {
        let client = OpenAiChatClient::builder()
            .model("test-model")
            .api_key("test-key")
            .transport(self.transport.clone());
        client.build().unwrap()
    }

    /// The bodies of all requests.
    pub(super) fn requests(&self) -> Vec<Value> {
        self.transport.bodies()
    }

    pub(super) fn is_chained(&self) -> bool {
        !self.state.lock().unwrap().chains.is_empty()
    }

    /// Each result had its call, and each call its result.
    pub(super) fn assert_clean(&self) {
        assert_eq!(self.state.lock().unwrap().errors, [""; 0]);
    }
}

fn error(status: StatusCode, kind: &str, message: &str) -> HttpReply {
    let body = json!({"error": {"message": message, "type": kind}});
    HttpReply::status(status, body.to_string())
}

/// The first thing that is wrong with the calls and the results of a history.
fn problem(history: &[Value]) -> Option<String> {
    let mut open = BTreeSet::new();
    for item in history {
        let id = item["call_id"].as_str().unwrap_or_default();
        if item["type"] == "function_call" {
            open.insert(id);
        } else if item["type"] == "function_call_output" && !open.remove(id) {
            return Some(format!("Unexpected tool result for {id}"));
        }
    }
    let id = open.pop_first()?;
    Some(format!("No tool output found for {id}"))
}

/// True when the person signed in, and the call after it has no result yet.
fn is_retry(input: &[Value]) -> bool {
    let is_told =
        |item: &Value| item["role"] == "user" && item.to_string().contains("I have signed in");
    let is_done = |item: &Value| {
        let id = item["call_id"].as_str().unwrap_or_default();
        item["type"] == "function_call_output" && id.starts_with("call_retry_")
    };
    input.iter().any(is_told) && !input.iter().any(is_done)
}

impl State {
    fn answer(&mut self, body: &Value) -> HttpReply {
        self.count += 1;
        let count = self.count;
        let input = match &body["input"] {
            Value::Array(items) => items.clone(),
            text => vec![json!({"type": "message", "role": "user", "content": text})],
        };
        let previous = body["previous_response_id"].as_str();
        let mut history = previous.map_or_else(Vec::new, |id| self.chains[id].clone());
        history.extend(input.clone());
        if let Some(problem) = problem(&history) {
            let answer = error(StatusCode::BAD_REQUEST, "invalid_request_error", &problem);
            self.errors.push(problem);
            return answer;
        }
        let is_end = body["tool_choice"] == "none";
        if is_end && self.settles == Settles::Fails {
            let status = StatusCode::INTERNAL_SERVER_ERROR;
            return error(status, "server_error", "settlement refused");
        }
        let names = match () {
            () if is_end && self.settles == Settles::Calls => vec!["learn___later".to_owned()],
            () if is_end => Vec::new(),
            () if count == 1 => self.names.clone(),
            () if is_retry(&input) => vec![PROTECTED.to_owned()],
            () => Vec::new(),
        };
        let kind = if count == 1 { "initial" } else { "retry" };
        let calls = names.iter().enumerate().map(|(index, name)| {
            json!({
                "type": "function_call", "id": format!("fc_{count}_{index}"), "name": name,
                "call_id": format!("call_{kind}_{index}"), "arguments": "{}", "status": "completed",
            })
        });
        let mut output: Vec<Value> = calls.collect();
        if output.is_empty() {
            let text = if is_end {
                "hidden settlement reply"
            } else {
                "done"
            };
            output.push(json!({
                "type": "message", "id": format!("msg_{count}"), "role": "assistant", "status": "completed",
                "content": [{"type": "output_text", "text": text, "annotations": [], "logprobs": []}],
            }));
        }
        let id = format!("resp_model_{count}");
        let answer = json!({
            "id": id, "object": "response", "created_at": 1_700_000_000, "model": "test-model",
            "status": "completed", "output": output, "tools": [], "metadata": {},
            "usage": {"input_tokens": 5, "output_tokens": 2, "total_tokens": 7},
        });
        if body["store"] != false {
            history.extend(output);
            self.chains.insert(id, history);
        }
        if body["stream"] == true {
            let reply = HttpReply::status(StatusCode::OK, events(&answer));
            return reply.with_header("content-type", "text/event-stream");
        }
        HttpReply::json(&answer)
    }
}

/// The same answer as events.
fn events(answer: &Value) -> String {
    let mut start = answer.clone();
    start["status"] = "in_progress".into();
    start["output"] = json!([]);
    start["usage"] = Value::Null;
    let mut events = vec![json!({"type": "response.created", "response": start})];
    for (index, item) in answer["output"].as_array().unwrap().iter().enumerate() {
        let mut first = item.clone();
        let mut delta = json!({"item_id": item["id"], "output_index": index});
        if item["type"] == "function_call" {
            first["arguments"] = "".into();
            delta["type"] = "response.function_call_arguments.delta".into();
            delta["delta"] = item["arguments"].clone();
        } else {
            first["content"] = json!([]);
            delta["type"] = "response.output_text.delta".into();
            delta["content_index"] = 0.into();
            delta["delta"] = item["content"][0]["text"].clone();
        }
        let (added, done) = ("response.output_item.added", "response.output_item.done");
        events.push(json!({"type": added, "output_index": index, "item": first}));
        events.push(delta);
        events.push(json!({"type": done, "output_index": index, "item": item}));
    }
    events.push(json!({"type": "response.completed", "response": answer}));
    let numbered = events.iter_mut().enumerate().map(|(number, event)| {
        event["sequence_number"] = number.into();
        format!(
            "event: {}\ndata: {event}\n\n",
            event["type"].as_str().unwrap()
        )
    });
    let mut text: String = numbered.collect();
    text.push_str("data: [DONE]\n\n");
    text
}

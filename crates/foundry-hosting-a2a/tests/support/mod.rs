//! A caller of the A2A protocol, and stores that a test can look into.
#![expect(dead_code, reason = "each test target uses another part")]

pub(crate) mod flows;
pub(crate) mod server;
#[path = "../../../foundry-hosting-invocations/tests/support/sessions.rs"]
pub(crate) mod sessions;
pub(crate) mod stores;
#[path = "../../../foundry-hosting-invocations/tests/support/tools.rs"]
pub(crate) mod tools;

use agent_framework_a2a::protocol::{
    AgentCapabilities, AgentCard, AgentInterface, AgentSkill, TRANSPORT_PROTOCOL_JSONRPC,
};
use agent_framework_core::Agent;
use agent_framework_foundry_hosting::{AgentSource, FoundryServer, HostConfig, Protocol};
use agent_framework_foundry_hosting_a2a::A2AHost;
use agent_framework_testkit::in_time;
use axum::Router;
use axum::body::Body;
use http::{HeaderMap, HeaderValue, Request};
use serde_json::{Value, json};
use tower::ServiceExt as _;

/// Stays below this in each test that reads a whole answer.
const LONGEST: usize = 1 << 26;

pub(crate) fn card_with(capabilities: AgentCapabilities) -> AgentCard {
    AgentCard {
        name: "agent".to_owned(),
        description: "An agent for host tests".to_owned(),
        version: "1.0.0".to_owned(),
        default_input_modes: vec!["text".to_owned()],
        default_output_modes: vec!["text".to_owned()],
        capabilities,
        supported_interfaces: vec![AgentInterface::new(
            "http://test/a2a",
            TRANSPORT_PROTOCOL_JSONRPC,
        )],
        skills: vec![AgentSkill {
            id: "test".to_owned(),
            name: "Test".to_owned(),
            description: "Test skill.".to_owned(),
            tags: vec!["test".to_owned()],
            examples: None,
            input_modes: None,
            output_modes: None,
            security_requirements: None,
        }],
        provider: None,
        documentation_url: None,
        icon_url: None,
        security_schemes: None,
        security_requirements: None,
        signatures: None,
    }
}

pub(crate) fn card() -> AgentCard {
    card_with(AgentCapabilities {
        streaming: Some(true),
        ..AgentCapabilities::default()
    })
}

pub(crate) fn host(agent: impl Agent + 'static) -> A2AHost {
    A2AHost::new(AgentSource::new(agent).unwrap(), card())
}

/// The settings on your own machine.
pub(crate) fn local() -> HostConfig {
    HostConfig::default()
}

/// The settings in the service.
pub(crate) fn hosted() -> HostConfig {
    HostConfig {
        is_hosted: true,
        agent_name: "agent".to_owned(),
        session_id: "sandbox".to_owned(),
        ..local()
    }
}

/// Somebody who calls a host.
#[derive(Clone)]
pub(crate) struct Caller {
    pub(crate) router: Router,
    pub(crate) headers: HeaderMap,
    pub(crate) path: String,
}

impl Caller {
    pub(crate) fn new(host: impl Protocol, config: HostConfig) -> Self {
        let server = FoundryServer::from(config).with(host).unwrap();
        let caller = Self {
            router: server.into_router(),
            headers: HeaderMap::new(),
            path: "/a2a".to_owned(),
        };
        caller.with_header("a2a-version", "1.0")
    }

    pub(crate) fn local(host: impl Protocol) -> Self {
        Self::new(host, local())
    }

    pub(crate) fn hosted(host: impl Protocol) -> Self {
        Self::new(host, hosted()).as_user("user-1", "call-1")
    }

    pub(crate) fn with_header(&self, name: &'static str, value: &str) -> Self {
        let mut caller = self.clone();
        let value = HeaderValue::from_str(value).unwrap();
        caller.headers.insert(name, value);
        caller
    }

    pub(crate) fn with_call(&self, call: &str) -> Self {
        self.with_header("x-agent-foundry-call-id", call)
    }

    pub(crate) fn as_user(&self, user: &str, call: &str) -> Self {
        self.with_header("x-agent-user-id", user).with_call(call)
    }

    /// The status, the headers and the text of an answer.
    pub(crate) async fn post(&self, body: String) -> (u16, HeaderMap, String) {
        let mut request = Request::post(&self.path).header("content-type", "application/json");
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        let request = request.body(Body::from(body)).unwrap();
        let response = in_time(self.router.clone().oneshot(request)).await.unwrap();
        let (parts, body) = response.into_parts();
        let body = in_time(axum::body::to_bytes(body, LONGEST)).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        (parts.status.as_u16(), parts.headers, body)
    }

    /// The whole answer of a method: `result` or `error`.
    pub(crate) async fn call(&self, method: &str, params: Value) -> Value {
        let (status, _, body) = self.post(envelope(method, &params)).await;
        assert_eq!(status, 200, "{body}");
        serde_json::from_str(&body).unwrap()
    }

    pub(crate) async fn error(&self, method: &str, params: Value) -> (i64, String) {
        let answer = self.call(method, params).await;
        error(&answer)
    }

    pub(crate) async fn result(&self, method: &str, params: Value) -> Value {
        let mut answer = self.call(method, params).await;
        assert!(answer.get("error").is_none(), "{answer}");
        answer["result"].take()
    }

    /// Sends a message and gives its task.
    pub(crate) async fn send(&self, message: Value) -> Value {
        let mut result = self
            .result("SendMessage", json!({"message": message}))
            .await;
        result["task"].take()
    }

    /// Sends a message, and does not wait for the end of its task.
    pub(crate) async fn begin(&self, message: Value) -> Value {
        let mut result = self.result("SendMessage", at_once(&message)).await;
        result["task"].take()
    }

    pub(crate) async fn refused(&self, message: Value) -> (i64, String) {
        self.error("SendMessage", json!({"message": message})).await
    }

    /// The events of a message, to the end of its stream.
    pub(crate) async fn stream(&self, message: Value) -> Vec<Value> {
        let params = json!({"message": message});
        let (status, _, body) = self.post(envelope("SendStreamingMessage", &params)).await;
        assert_eq!(status, 200, "{body}");
        let lines = body.lines().filter_map(|line| line.strip_prefix("data:"));
        let events = lines.map(|line| serde_json::from_str::<Value>(line).unwrap());
        events.map(|mut event| event["result"].take()).collect()
    }

    pub(crate) async fn get(&self, task: &Value) -> Value {
        self.result("GetTask", json!({"id": task["id"]})).await
    }

    pub(crate) async fn cancel(&self, task: &Value) -> Value {
        self.result("CancelTask", json!({"id": task["id"]})).await
    }

    /// Reads the task until it has this state.
    pub(crate) async fn until_state(&self, task: &Value, state: &str) -> Value {
        in_time(async {
            loop {
                let now = self.get(task).await;
                if self::state(&now) == state {
                    return now;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
    }
}

pub(crate) fn envelope(method: &str, params: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string()
}

pub(crate) fn at_once(message: &Value) -> Value {
    json!({"message": message, "configuration": {"returnImmediately": true}})
}

pub(crate) fn error(answer: &Value) -> (i64, String) {
    let error = &answer["error"];
    let code = error["code"].as_i64();
    let code = code.unwrap_or_else(|| panic!("no error: {answer}"));
    (code, error["message"].as_str().unwrap().to_owned())
}

pub(crate) fn message(part: Value) -> Value {
    let id = uuid::Uuid::new_v4().to_string();
    let mut message = json!({"messageId": id, "role": "ROLE_USER"});
    message["parts"] = Value::Array(vec![part]);
    message
}

pub(crate) fn text(text: &str) -> Value {
    message(json!({"text": text}))
}

/// The message goes on with the task.
pub(crate) fn on(task: &Value, mut message: Value) -> Value {
    message["taskId"] = task["id"].clone();
    message["contextId"] = task["contextId"].clone();
    message
}

/// The message starts a new task in the conversation of another one.
pub(crate) fn beside(task: &Value, mut message: Value) -> Value {
    message["contextId"] = task["contextId"].clone();
    message
}

pub(crate) fn state(task: &Value) -> &str {
    let state = task["status"]["state"].as_str();
    state.unwrap_or_else(|| panic!("no task: {task}"))
}

pub(crate) fn status_parts(task: &Value) -> Vec<Value> {
    let parts = task["status"]["message"]["parts"].as_array();
    parts.cloned().unwrap_or_default()
}

pub(crate) fn status_text(task: &Value) -> String {
    status_parts(task)[0]["text"].as_str().unwrap().to_owned()
}

pub(crate) fn request_ids(task: &Value) -> Vec<String> {
    let parts = status_parts(task);
    let ids = parts
        .iter()
        .filter_map(|part| part["data"]["request_id"].as_str());
    ids.map(str::to_owned).collect()
}

/// The texts of the first artifact.
pub(crate) fn answer(task: &Value) -> Vec<&str> {
    texts(&task["artifacts"][0])
}

pub(crate) fn texts(artifact: &Value) -> Vec<&str> {
    let parts = artifact["parts"].as_array().into_iter().flatten();
    parts.map(|part| part["text"].as_str().unwrap()).collect()
}

pub(crate) fn decide<I: AsRef<str>>(ids: &[I], approved: bool) -> Value {
    let one = |id: &I| (id.as_ref().to_owned(), json!({"approved": approved}));
    let responses: serde_json::Map<String, Value> = ids.iter().map(one).collect();
    message(json!({"data": {"responses": responses}}))
}

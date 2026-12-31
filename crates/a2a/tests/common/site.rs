//! A server for A2A on this machine.

use agent_framework_a2a::A2AServer;
use agent_framework_a2a::protocol::*;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// A server at a free port. It ends with this value.
pub struct Site {
    pub url: String,
    work: JoinHandle<()>,
}

impl Drop for Site {
    fn drop(&mut self) {
        self.work.abort();
    }
}

/// What a server answered.
#[derive(Debug)]
pub struct Answered {
    pub status: u16,
    pub kind: String,
    pub text: String,
}

impl Answered {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap()
    }

    /// The events of a stream.
    pub fn events(&self) -> Vec<Value> {
        let lines = self.text.lines();
        let data = lines.filter_map(|line| line.strip_prefix("data:"));
        data.map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

impl Site {
    pub async fn start(router: axum::Router) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let work = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self { url, work }
    }

    pub async fn of(server: &A2AServer) -> Self {
        Self::start(server.router()).await
    }

    /// One request of a caller. An empty body asks with `GET`.
    pub async fn ask(&self, caller: &str, path: &str, body: Option<&Value>) -> Answered {
        let client = reqwest::Client::new();
        let url = format!("{}{path}", self.url);
        let request = match body {
            Some(body) => client
                .post(url)
                .header("content-type", "application/json")
                .body(body.to_string()),
            None => client.get(url),
        };
        let request = request
            .header("a2a-version", "1.0")
            .header("x-caller", caller);
        let work = async {
            let reply = request.send().await.unwrap();
            let kind = reply.headers().get("content-type");
            let kind = kind.map(|kind| kind.to_str().unwrap().to_owned());
            Answered {
                status: reply.status().as_u16(),
                kind: kind.unwrap_or_default(),
                text: reply.text().await.unwrap(),
            }
        };
        super::remote::in_time(work).await
    }

    /// A call of JSON-RPC.
    pub async fn call(&self, caller: &str, method: &str, params: &Value) -> Answered {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        self.ask(caller, "/", Some(&body)).await
    }

    /// The result of a call of JSON-RPC.
    pub async fn result(&self, caller: &str, method: &str, params: &Value) -> Value {
        let answered = self.call(caller, method, params).await;
        let mut json = answered.json();
        assert_eq!(json.get("error"), None, "{json}");
        json["result"].take()
    }

    /// The error of a call of JSON-RPC.
    pub async fn error(&self, caller: &str, method: &str, params: &Value) -> (i64, String) {
        let json = self.call(caller, method, params).await.json();
        let error = json
            .get("error")
            .unwrap_or_else(|| panic!("no error: {json}"));
        let text = error["message"].as_str().unwrap().to_owned();
        (error["code"].as_i64().unwrap(), text)
    }
}

/// The parameters that send a text.
pub fn text(text: &str) -> Value {
    parts(&json!([{"text": text}]))
}

/// The parameters that send these parts.
pub fn parts(parts: &Value) -> Value {
    json!({"message": {"messageId": "m-1", "role": "ROLE_USER", "parts": parts}})
}

/// The same parameters with one more field, for example at `/message/taskId`.
pub fn with(mut params: Value, path: &str, value: Value) -> Value {
    let (parent, name) = path.rsplit_once('/').unwrap();
    let parent = params.pointer_mut(parent).unwrap();
    parent
        .as_object_mut()
        .unwrap()
        .insert(name.to_owned(), value);
    params
}

/// The name of the caller from a header.
#[expect(clippy::unnecessary_wraps, reason = "a rule can refuse")]
pub fn by_header(params: &agent_framework_a2a::server::ServiceParams) -> Result<String, A2AError> {
    let named = params.get("x-caller").and_then(|names| names.first());
    Ok(named.cloned().unwrap_or_default())
}

/// A card with these capabilities.
pub fn card(capabilities: AgentCapabilities) -> AgentCard {
    AgentCard {
        name: "Guide".to_owned(),
        description: "Knows the way".to_owned(),
        version: "1.0".to_owned(),
        supported_interfaces: vec![AgentInterface::new("https://agents.example/", "JSONRPC")],
        capabilities,
        default_input_modes: vec!["text/plain".to_owned()],
        default_output_modes: vec!["text/plain".to_owned()],
        skills: Vec::new(),
        provider: None,
        documentation_url: None,
        icon_url: None,
        security_schemes: None,
        security_requirements: None,
        signatures: None,
    }
}

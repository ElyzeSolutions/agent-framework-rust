//! Sends requests to a server without a network.

use std::sync::Arc;

use agent_framework_core::Environment;
use agent_framework_devui::access::SignIn;
use agent_framework_devui::{DevUi, Server};
use agent_framework_testkit::in_time;
use axum::Router;
use axum::body::{Body, to_bytes};
use http::{HeaderMap, Request};
use serde_json::{Value, json};
use tower_service::Service as _;

/// A server for one test.
#[derive(Clone)]
pub struct Site {
    pub server: Arc<Server>,
}

/// What the server sent.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub text: String,
}

/// A request to the own computer.
pub fn request(method: &str, path: &str) -> http::request::Builder {
    let request = Request::builder().method(method).uri(path);
    request.header("host", "127.0.0.1")
}

/// Sends a request to a router.
pub async fn send(router: &Router, request: Request<Body>) -> Reply {
    in_time(async {
        let answer = router.clone().call(request).await.unwrap();
        let (parts, body) = answer.into_parts();
        let body = to_bytes(body, usize::MAX).await.unwrap();
        Reply {
            status: parts.status.as_u16(),
            headers: parts.headers,
            text: String::from_utf8_lossy(&body).into_owned(),
        }
    })
    .await
}

impl Site {
    /// A server without a token. No variable of this computer counts.
    pub fn new(devui: DevUi) -> Self {
        Self::strict(devui.sign_in(SignIn::Off))
    }

    /// A server with the rules that the test chose.
    pub fn strict(devui: DevUi) -> Self {
        let server = devui.environment(Environment::empty()).build().unwrap();
        Self {
            server: Arc::new(server),
        }
    }

    pub fn router(&self) -> Router {
        self.server.router()
    }

    pub async fn send(&self, request: Request<Body>) -> Reply {
        send(&self.router(), request).await
    }

    /// Sends a request without a body.
    pub async fn ask(&self, method: &str, path: &str) -> Reply {
        self.send(request(method, path).body(Body::empty()).unwrap())
            .await
    }

    pub async fn get(&self, path: &str) -> Reply {
        self.ask("GET", path).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Reply {
        let request = request("POST", path).header("content-type", "application/json");
        self.send(request.body(body.to_string().into()).unwrap())
            .await
    }

    /// Runs an entity and gives the events.
    pub async fn run(&self, entity: &str, input: Value) -> Vec<Value> {
        self.run_in(entity, input, None).await
    }

    /// The same in a conversation.
    pub async fn run_in(
        &self,
        entity: &str,
        input: Value,
        conversation: Option<&str>,
    ) -> Vec<Value> {
        let order = json!({
            "metadata": { "entity_id": entity },
            "input": input,
            "stream": true,
            "conversation": conversation,
        });
        self.post("/v1/responses", &order).await.events()
    }

    /// The id of a new conversation.
    pub async fn conversation(&self) -> String {
        let made = self.post("/v1/conversations", &json!({})).await.json();
        made["id"].as_str().unwrap().to_owned()
    }
}

impl Reply {
    /// The body of an answer without an error.
    pub fn json(&self) -> Value {
        assert!((200..300).contains(&self.status), "{self:?}");
        serde_json::from_str(&self.text).unwrap()
    }

    /// The events. The stream must end with its last word.
    pub fn events(&self) -> Vec<Value> {
        assert_eq!(self.status, 200, "{}", self.text);
        let kind = self.header("content-type").unwrap();
        assert!(kind.starts_with("text/event-stream"), "{kind}");
        let blocks = self.text.split("\n\n").filter(|block| !block.is_empty());
        let mut data: Vec<&str> = blocks
            .filter_map(|block| block.strip_prefix("data: "))
            .collect();
        assert_eq!(data.pop(), Some("[DONE]"));
        let events = data.into_iter().map(serde_json::from_str);
        events.collect::<Result<_, _>>().unwrap()
    }

    /// The only value of a header.
    pub fn header(&self, name: &str) -> Option<&str> {
        let all = self.headers(name);
        assert!(all.len() < 2, "{name} is there more than once");
        all.first().copied()
    }

    /// Each value of a header.
    pub fn headers(&self, name: &str) -> Vec<&str> {
        let all = self.headers.get_all(name).iter();
        all.map(|value| value.to_str().unwrap()).collect()
    }
}

/// The types of events, in their order.
pub fn types(events: &[Value]) -> Vec<&str> {
    let types = events.iter().map(|event| event["type"].as_str().unwrap());
    types.collect()
}

/// All events of this type.
pub fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| event["type"] == kind)
        .collect()
}

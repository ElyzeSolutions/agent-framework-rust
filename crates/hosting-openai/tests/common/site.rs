//! Sends requests to a router without a network.

use agent_framework_hosting::Owner;
use agent_framework_hosting::web::{OwnerRule, WebLimits};
use agent_framework_testkit::in_time;
use axum::Router;
use axum::body::{Body, to_bytes};
use http::{HeaderMap, Request};
use serde_json::Value;
use tower_service::Service as _;

/// A server and the person who calls it. `Site { person: "ben", ..site }` is the same server for another person.
#[derive(Clone)]
pub struct Site {
    pub router: Router,
    pub person: &'static str,
}

/// The rule of all tests: the header `x-user` names the person.
pub fn rule() -> OwnerRule {
    OwnerRule::new(|request| {
        let name = request.headers.get("x-user")?.to_str().ok()?;
        Owner::new(name).ok()
    })
}

impl Site {
    /// Puts the routes that this function makes below `/v1`.
    pub fn new(routes: impl FnOnce(OwnerRule, WebLimits) -> Router) -> Self {
        let routes = routes(rule(), WebLimits::default());
        Self {
            router: Router::new().nest("/v1", routes),
            person: "ana",
        }
    }

    pub async fn send(&self, method: &str, path: &str, body: impl Into<Body>) -> Answer {
        let request = Request::builder()
            .method(method)
            .uri(format!("/v1{path}"))
            .header("x-user", self.person)
            .header("content-type", "application/json")
            .body(body.into())
            .unwrap();
        in_time(async {
            let answer = self.router.clone().call(request).await.unwrap();
            let (parts, body) = answer.into_parts();
            let body = to_bytes(body, usize::MAX).await.unwrap();
            Answer {
                status: parts.status.as_u16(),
                headers: parts.headers,
                text: String::from_utf8(body.to_vec()).unwrap(),
            }
        })
        .await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Answer {
        self.send("POST", path, body.to_string()).await
    }
}

/// What the server sent.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub headers: HeaderMap,
    pub text: String,
}

impl Answer {
    /// The body of an answer without an error.
    pub fn json(&self) -> Value {
        assert!((200..300).contains(&self.status), "{self:?}");
        serde_json::from_str(&self.text).unwrap()
    }

    /// The text of an error with this status.
    pub fn error(&self, status: u16) -> String {
        assert_eq!(self.status, status, "{}", self.text);
        let body: Value = serde_json::from_str(&self.text).unwrap();
        body["error"]["message"].as_str().unwrap().to_owned()
    }

    /// The events. The name of each one is its `type`.
    pub fn events(&self) -> Vec<Value> {
        assert_eq!(self.status, 200, "{}", self.text);
        let kind = self.headers["content-type"].to_str().unwrap();
        assert!(kind.starts_with("text/event-stream"), "{kind}");
        let blocks = self.text.split("\n\n").filter(|block| !block.is_empty());
        let events = blocks.map(|block| {
            let (name, data) = block.split_once('\n').unwrap();
            let data: Value = serde_json::from_str(data.strip_prefix("data: ").unwrap()).unwrap();
            assert_eq!(name.strip_prefix("event: ").unwrap(), data["type"]);
            data
        });
        events.collect()
    }
}

//! The caller of the routes in a test.

use std::sync::Arc;

use agent_framework_azurefunctions::{HttpReply, HttpRequest};
use http::Method;
use serde_json::Value;

use super::{Stage, read};

const SERVER: &str = "https://example.test/api/workflow";

/// A request that starts a run.
pub fn start(workflow: &str, body: impl Into<bytes::Bytes>) -> HttpRequest {
    HttpRequest::new(Method::POST, format!("{SERVER}/{workflow}/run")).with_body(body.into())
}

pub fn status(workflow: &str, run: &str) -> HttpRequest {
    let url = format!("{SERVER}/{workflow}/status/{run}");
    HttpRequest::new(Method::GET, url).with_route("instanceId", run)
}

pub fn respond(
    workflow: &str,
    run: &str,
    question: &str,
    body: impl Into<bytes::Bytes>,
) -> HttpRequest {
    let url = format!("{SERVER}/{workflow}/respond/{run}/{question}");
    HttpRequest::new(Method::POST, url)
        .with_header("Content-Type", "application/json")
        .with_route("instanceId", run)
        .with_route("requestId", question)
        .with_body(body.into())
}

/// The status and the JSON of an answer.
pub fn json_of(reply: &HttpReply) -> (u16, Value) {
    assert_eq!(reply.content_type, "application/json");
    (reply.status.as_u16(), read(&reply.body))
}

impl Stage {
    pub async fn start(&self, workflow: &str, request: &HttpRequest) -> HttpReply {
        let backend = Arc::new(self.clone());
        self.app.start_workflow(workflow, backend, request).await
    }

    pub async fn status(&self, workflow: &str, request: &HttpRequest) -> HttpReply {
        let backend = Arc::new(self.clone());
        self.app.workflow_status(workflow, backend, request).await
    }

    pub async fn respond(&self, workflow: &str, request: &HttpRequest) -> HttpReply {
        let backend = Arc::new(self.clone());
        self.app.answer_workflow(workflow, backend, request).await
    }

    /// Starts the run `root` with this input and goes on until it ends or waits.
    pub async fn run_root(&self, workflow: &str, input: &Value) {
        let request = start(workflow, input.to_string()).with_query("runId", "root");
        assert_eq!(self.start(workflow, &request).await.status, 202);
        self.work().await;
    }

    /// The JSON of the status of the run `root`.
    pub async fn root(&self, workflow: &str) -> Value {
        let reply = self.status(workflow, &status(workflow, "root")).await;
        let (code, body) = json_of(&reply);
        assert_eq!(code, 200, "{body}");
        body
    }

    /// The ids of the open questions of the run `root`.
    pub async fn questions(&self, workflow: &str) -> Vec<String> {
        let body = self.root(workflow).await;
        let open = body["pendingHumanInputRequests"].as_array();
        let open = open.into_iter().flatten();
        open.map(|one| one["requestId"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Sends an answer to the run `root` over the route and goes on. Gives the status of the answer.
    pub async fn reply(&self, workflow: &str, question: &str, answer: &Value) -> u16 {
        let request = respond(workflow, "root", question, answer.to_string());
        let reply = self.respond(workflow, &request).await;
        self.work().await;
        reply.status.as_u16()
    }
}

//! Python: `devui/tests/devui/test_openai_sdk_integration.py`.
//!
//! The Python tests call a server with the client of the service. Here the same requests go over a real connection.

use agent_framework_core::{Environment, StopToken};
use agent_framework_devui::DevUi;
use agent_framework_devui::access::SignIn;
use agent_framework_testkit::{FakeClient, in_time};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use crate::helpers::{entities, loader};

/// A server that listens on the own computer.
struct Listening {
    address: String,
    stop: StopToken,
    _folder: tempfile::TempDir,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.stop.stop("the test ends");
    }
}

async fn listening() -> Listening {
    let folder = entities();
    let devui = DevUi::new().folder(folder.path(), loader(&FakeClient::default()));
    let devui = devui.sign_in(SignIn::Off).environment(Environment::empty());
    let server = devui.without_screen().build().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let stop = StopToken::new();
    let token = stop.clone();
    tokio::spawn(async move { server.serve_on(listener, token).await.unwrap() });
    Listening {
        address,
        stop,
        _folder: folder,
    }
}

impl Listening {
    /// Sends a request as the client does, and gives the body of the answer.
    async fn call(&self, method: &str, path: &str, body: &Value) -> String {
        let body = body.to_string();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer not-needed\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.address,
            body.len()
        );
        let answer = in_time(async {
            let mut stream = TcpStream::connect(&self.address).await.unwrap();
            stream.write_all(head.as_bytes()).await.unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).await.unwrap();
            answer
        });
        let answer = answer.await;
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        answer.split_once("\r\n\r\n").unwrap().1.to_owned()
    }

    async fn json(&self, method: &str, path: &str, body: &Value) -> Value {
        serde_json::from_str(&self.call(method, path, body).await).unwrap()
    }

    /// The first agent, as a program finds it.
    async fn agent(&self) -> String {
        let all = self.json("GET", "/v1/entities", &json!({})).await;
        let mut all = all["entities"].as_array().unwrap().iter();
        let agent = all.find(|one| one["type"] == "agent").unwrap();
        agent["id"].as_str().unwrap().to_owned()
    }

    async fn respond(&self, mut order: Value) -> Value {
        order["metadata"] = json!({ "entity_id": self.agent().await });
        let response = self.json("POST", "/v1/responses", &order).await;
        assert_eq!(response["object"], "response");
        response
    }
}

fn text(response: &Value) -> &str {
    response["output"][0]["content"][0]["text"]
        .as_str()
        .unwrap()
}

#[tokio::test]
async fn test_openai_sdk_responses_create_with_entity_id() {
    let server = listening().await;
    let response = server.respond(json!({ "input": "What is 2+2?" })).await;
    assert_eq!(text(&response), "test response - What is 2+2?");
}

#[tokio::test]
async fn test_openai_sdk_responses_create_streaming() {
    let server = listening().await;
    let order = json!({
        "input": "Count to 3",
        "stream": true,
        "metadata": { "entity_id": server.agent().await },
    });
    let body = server.call("POST", "/v1/responses", &order).await;
    for part in [
        "response.created",
        "response.output_text.delta",
        "response.completed",
    ] {
        assert!(body.contains(part), "{part} is not in {body}");
    }
    assert!(body.contains("data: [DONE]"), "{body}");
}

#[tokio::test]
async fn test_openai_sdk_with_conversations() {
    let server = listening().await;
    let made = server
        .json("POST", "/v1/conversations", &json!({ "metadata": {} }))
        .await;
    let id = made["id"].as_str().unwrap();
    for question in ["My name is Alice", "What is my name?"] {
        let order = json!({ "input": question, "conversation": id });
        let response = server.respond(order).await;
        assert_eq!(text(&response), format!("test response - {question}"));
    }
    let path = format!("/v1/conversations/{id}/items");
    let items = server.json("GET", &path, &json!({})).await;
    let items = items["data"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(items[0]["content"][0]["text"], "My name is Alice");
}

#[tokio::test]
async fn test_openai_sdk_with_model_and_entity_id() {
    let server = listening().await;
    let order = json!({ "input": "Hello", "model": "custom-model-name" });
    let response = server.respond(order).await;
    assert_eq!(response["model"], "custom-model-name");
}

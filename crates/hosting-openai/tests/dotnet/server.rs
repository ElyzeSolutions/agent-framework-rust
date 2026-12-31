//! Servers for the tests, and short ways to read their answers.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Agent;
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::conversations::{ConversationsServer, MemoryConversations};
use agent_framework_hosting_openai::responses::ResponsesServer;
use agent_framework_testkit::{ScriptedAgent, in_time};
use serde_json::{Value, json};

use crate::site::{Answer, Site};

/// The Responses API for this agent.
pub fn hosting(agent: impl Agent + 'static) -> Site {
    site_of(&ResponsesServer::new(AgentState::new(agent)))
}

pub fn site_of(server: &ResponsesServer) -> Site {
    Site::new(|rule, limits| server.router(rule, limits))
}

/// The Responses API and the Conversations API.
pub fn with_conversations(agent: impl Agent + 'static) -> Site {
    let store = Arc::new(MemoryConversations::default());
    let server =
        ResponsesServer::new(AgentState::new(agent)).conversations(Arc::clone(&store) as _);
    let conversations = ConversationsServer::new(store);
    Site::new(|rule, limits| {
        let router = server.router(rule.clone(), limits);
        router.merge(conversations.router(rule, limits))
    })
}

pub fn saying(text: &str) -> Site {
    hosting(ScriptedAgent::saying(text))
}

impl Site {
    pub async fn get(&self, path: &str) -> Answer {
        self.send("GET", path, "").await
    }

    pub async fn delete(&self, path: &str) -> Answer {
        self.send("DELETE", path, "").await
    }

    /// The whole answer.
    pub async fn respond(&self, body: Value) -> Value {
        self.post("/responses", &body).await.json()
    }

    /// The events of the answer.
    pub async fn stream(&self, mut body: Value) -> Vec<Value> {
        body["stream"] = json!(true);
        self.post("/responses", &body).await.events()
    }

    pub async fn new_conversation(&self) -> String {
        let made = self.post("/conversations", &json!({})).await.json();
        made["id"].as_str().unwrap().to_owned()
    }

    /// The roles and texts of the messages in a conversation, the oldest one first.
    pub async fn items(&self, conversation: &str) -> Vec<(String, String)> {
        let path = format!("/conversations/{conversation}/items?order=asc");
        let items = self.get(&path).await.json();
        let items = items["data"].as_array().unwrap().iter();
        let text = |item: &Value| {
            let role = item["role"].as_str().unwrap().to_owned();
            (
                role,
                item["content"][0]["text"].as_str().unwrap().to_owned(),
            )
        };
        items.map(text).collect()
    }

    /// Waits until an answer in the background ended.
    pub async fn end_of(&self, id: &str) -> Value {
        in_time(async {
            loop {
                let answer = self.get(&format!("/responses/{id}")).await.json();
                if !["queued", "in_progress"].contains(&answer["status"].as_str().unwrap()) {
                    return answer;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
    }
}

pub fn id(answer: &Value) -> String {
    answer["id"].as_str().unwrap().to_owned()
}

pub fn kinds(events: &[Value]) -> Vec<&str> {
    let kinds = events.iter().map(|event| event["type"].as_str().unwrap());
    kinds.collect()
}

/// The events of this kind.
pub fn of<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| event["type"] == kind)
        .collect()
}

/// The text of the messages in a whole answer.
pub fn text(answer: &Value) -> String {
    let items = answer["output"].as_array().unwrap().iter();
    let parts = items
        .filter_map(|item| item["content"].as_array())
        .flatten();
    parts.filter_map(|part| part["text"].as_str()).collect()
}

/// The text that came in pieces.
pub fn streamed(events: &[Value]) -> String {
    let deltas = of(events, "response.output_text.delta");
    let deltas = deltas.iter().map(|event| event["delta"].as_str().unwrap());
    deltas.collect()
}

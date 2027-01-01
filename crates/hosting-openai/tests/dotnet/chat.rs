//! Servers for the tests of Chat Completions, and short ways to read their answers.

use agent_framework_core::Agent;
use agent_framework_core::types::JsonMap;
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::chat_completions::{
    ChatCompletionsRun, ChatCompletionsServer, chat_completions_to_run,
};
use serde_json::{Value, json};

use crate::site::{Answer, Site};

pub const PATH: &str = "/chat/completions";

/// A server that lets all options and all roles through.
pub fn chat(agent: impl Agent + 'static) -> Site {
    chat_with(agent, AllowedOptions::all().trust_client_instructions(true))
}

pub fn chat_with(agent: impl Agent + 'static, allowed: AllowedOptions) -> Site {
    let server = ChatCompletionsServer::new(AgentState::new(agent)).allowed(allowed);
    Site::new(|rule, limits| server.router(rule, limits))
}

/// A request with one text.
pub fn ask(text: &str) -> Value {
    json!({"model": "test-model", "messages": [{"role": "user", "content": text}]})
}

/// The run of a request, with all options.
pub fn run(body: Value) -> ChatCompletionsRun {
    chat_completions_to_run(&map(body), &AllowedOptions::all()).unwrap()
}

/// The run of a short request with this option.
pub fn run_with(option: &str, value: Value) -> ChatCompletionsRun {
    let mut body = ask("Hi");
    body[option] = value;
    run(body)
}

/// The field that is wrong, and the text of the error.
pub fn refused(option: &str, value: Value) -> String {
    let mut body = ask("Hi");
    body[option] = value;
    let error = chat_completions_to_run(&map(body), &AllowedOptions::all()).unwrap_err();
    assert_eq!(error.param.as_deref(), Some(option));
    error.message.into_owned()
}

pub fn map(body: Value) -> JsonMap {
    serde_json::from_value(body).unwrap()
}

impl Site {
    /// The whole answer.
    pub async fn complete(&self, body: &Value) -> Value {
        self.post(PATH, body).await.json()
    }

    /// The chunks of a complete answer.
    pub async fn chunks(&self, body: &Value) -> Vec<Value> {
        let mut body = body.clone();
        body["stream"] = json!(true);
        self.post(PATH, &body).await.chunks()
    }
}

impl Answer {
    /// The chunks, after a check that the last event says that the answer is complete.
    pub fn chunks(&self) -> Vec<Value> {
        assert_eq!(self.status, 200, "{}", self.text);
        let kind = self.headers["content-type"].to_str().unwrap();
        assert!(kind.starts_with("text/event-stream"), "{kind}");
        let chunks = self.text.strip_suffix("data: [DONE]\n\n").unwrap();
        read_chunks(chunks)
    }
}

pub fn read_chunks(text: &str) -> Vec<Value> {
    let blocks = text.split("\n\n").filter(|block| !block.is_empty());
    blocks
        .map(|block| serde_json::from_str(block.strip_prefix("data: ").unwrap()).unwrap())
        .collect()
}

/// The text of all chunks.
pub fn said(chunks: &[Value]) -> String {
    let texts = chunks.iter();
    texts
        .filter_map(|chunk| chunk["choices"][0]["delta"]["content"].as_str())
        .collect()
}

/// The reasons for an end. A good answer has one, in its last chunk with a choice.
pub fn reasons(chunks: &[Value]) -> Vec<&str> {
    let reasons = chunks.iter();
    reasons
        .filter_map(|chunk| chunk["choices"][0]["finish_reason"].as_str())
        .collect()
}

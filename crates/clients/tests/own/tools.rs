//! The selection of tools.

use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};

use agent_framework_clients::{ChatLayers as _, NearestTools};
use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, ChatRequest, Tool, ToolChoice};
use agent_framework_testkit::{FakeClient, tool};
use serde_json::json;

use crate::{ask, request};

/// The vector of a text counts these words in it.
const WORDS: [&str; 3] = ["weather", "money", "music"];

#[derive(Clone, Default)]
pub struct Words {
    seen: Arc<Mutex<Vec<String>>>,
    fails: bool,
}

impl EmbeddingClient for Words {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        _options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(async move {
            if self.fails {
                return Err(Error::new(ErrorKind::Integration, "no vectors"));
            }
            let texts = inputs.iter().filter_map(Content::as_text);
            let mut seen = self.seen.lock().unwrap();
            Ok(texts
                .map(|text| {
                    seen.push(text.to_owned());
                    WORDS.map(|word| if text.contains(word) { 1.0 } else { 0.0 })
                })
                .collect())
        })
    }
}

fn tools() -> Vec<Tool> {
    let names = ["play_music", "send_money", "get_weather", "other"];
    names.map(|name| tool(name, &[], |_| String::new())).into()
}

fn asking(text: &str, tools: Vec<Tool>) -> ChatRequest {
    let mut request = request(text);
    request.options.tools = tools;
    request
}

async fn chosen(selector: NearestTools, request: ChatRequest) -> Vec<String> {
    let model = FakeClient::default();
    let client = model.clone().layers().select_tools(selector).build();
    ask(&client, request).await.unwrap();
    let tools = model.requests().remove(0).options.tools;
    tools.iter().map(|tool| tool.name().to_owned()).collect()
}

fn nearest(words: &Words, limit: usize) -> NearestTools {
    NearestTools::new(words.clone(), NonZeroUsize::new(limit).unwrap())
}

#[tokio::test]
async fn the_nearest_tools_stay_in_their_order() {
    let words = Words::default();
    let question = "money for music";
    let kept = chosen(nearest(&words, 2), asking(question, tools())).await;
    assert_eq!(kept, ["play_music", "send_money"]);
}

#[tokio::test]
async fn only_the_last_question_counts() {
    let words = Words::default();
    let mut request = asking("money", tools());
    request.messages.push(Message::user("weather"));
    request.messages.push(Message::assistant("music"));
    assert_eq!(chosen(nearest(&words, 1), request).await, ["get_weather"]);
    assert!(!words.seen.lock().unwrap().contains(&"money".to_owned()));
}

#[tokio::test]
async fn tools_that_the_request_needs_always_stay() {
    let words = Words::default();
    let search = json!({"type": "web_search"});
    let mut all = tools();
    all.push(Tool::service(search.as_object().unwrap().clone()));
    let mut request = asking("weather", all);
    request.options.tool_choice = Some(ToolChoice::function("other"));
    let selector = nearest(&words, 3).always(|tool| tool.name() == "send_money");
    let kept = chosen(selector, request).await;
    assert_eq!(kept.len(), 3);
    assert_eq!(kept[..2], ["send_money", "other"]);
}

#[tokio::test]
async fn few_tools_and_no_question_need_no_vectors() {
    let words = Words::default();
    let kept = chosen(nearest(&words, 4), asking("weather", tools())).await;
    assert_eq!(kept.len(), 4);
    let kept = chosen(nearest(&words, 1), asking(" ", tools())).await;
    assert_eq!(kept.len(), 4);
    assert_eq!(words.seen.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn the_vector_of_a_tool_is_made_one_time() {
    let words = Words::default();
    let model = FakeClient::default();
    let layers = model.clone().layers();
    let client = layers.select_tools(nearest(&words, 1)).build();
    for _ in 0..3 {
        ask(&client, asking("weather", tools())).await.unwrap();
    }
    // The four tools, and the question three times.
    assert_eq!(words.seen.lock().unwrap().len(), 7);
}

#[tokio::test]
async fn a_failure_of_the_vectors_is_an_error_of_the_request() {
    let words = Words {
        fails: true,
        ..Words::default()
    };
    let model = FakeClient::default();
    let layers = model.clone().layers();
    let client = layers.select_tools(nearest(&words, 1)).build();
    let error = ask(&client, asking("weather", tools())).await.unwrap_err();
    assert_eq!(error.message(), "no vectors");
    assert_eq!(model.calls(), 0);
}

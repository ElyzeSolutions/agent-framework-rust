//! Compaction runs before each model call. What it hides stays hidden for the rest of the run.

use agent_framework_core::transcript::{Change, CharacterEstimate, MessageList, Tokenizer};
use agent_framework_core::types::{Content, Message, Result};
use agent_framework_core::{BoxFuture, ChatRequest, Compaction, CompactionStrategy};
use agent_framework_testkit::{FakeClient, Play, answer, contents, options, say, tool};
use serde_json::json;

use super::{arg, call, processed};

/// Hides the message at `index` and tells the run.
fn hide(messages: &mut MessageList, index: usize) {
    let entry = &mut messages.entries_mut()[index];
    entry.marks.exclude("test");
    let (key, marks) = (entry.key(), entry.marks.clone());
    if let Some(key) = key {
        messages.record(Change::Marks { key, marks });
    }
}

/// Hides the first message when there is another one.
struct HideOldest;

impl CompactionStrategy for HideOldest {
    fn name(&self) -> &'static str {
        "hide oldest"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let is_new = messages.len() > 1 && !messages.entries()[0].is_excluded();
            if is_new {
                hide(messages, 0);
            }
            Ok(is_new)
        })
    }
}

/// Hides the oldest messages until the rest is not above this number of tokens. A result goes together with its call.
struct Budget(u64);

fn tokens<'a>(messages: impl IntoIterator<Item = &'a Message>) -> u64 {
    let count = |content: &Content| match content.as_function_result() {
        // The JSON has the text of a result two times.
        Some(result) => CharacterEstimate.count(result.text()),
        None => CharacterEstimate.count(&json!(content).to_string()),
    };
    contents(messages).into_iter().map(count).sum()
}

impl CompactionStrategy for Budget {
    fn name(&self) -> &'static str {
        "budget"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let mut has_changed = false;
            for index in 0..messages.len() {
                let entry = &messages.entries()[index];
                let is_result = entry.message.role.as_str() == "tool";
                let is_too_long = tokens(messages.visible()) > self.0;
                if !entry.is_excluded() {
                    if !(is_too_long || has_changed && is_result) {
                        break;
                    }
                    hide(messages, index);
                    has_changed = true;
                }
            }
            Ok(has_changed)
        })
    }
}

fn roles(request: &ChatRequest) -> Vec<&str> {
    let messages = request.messages.visible();
    messages.map(|message| message.role.as_str()).collect()
}

#[tokio::test]
async fn test_function_loop_applies_compaction_projection_each_model_call() {
    let client = FakeClient::new([
        answer(vec![call("1", "test_function", "value1")]),
        say("done"),
    ]);
    let tool = tool("test_function", &["arg1"], processed);
    let play = Play::new(&client, options(&[tool]));
    let play = play.config(|config| config.compaction = Compaction::new(HideOldest));
    play.whole().await.unwrap();
    let requests = client.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(roles(&requests[0]), ["user"]);
    assert_eq!(roles(&requests[1]), ["assistant", "tool"]);
}

/// The strategy of the Python test is in the compaction crate. The loop does not know it, so a small one takes its place.
#[tokio::test]
async fn test_function_loop_token_budget_strategy_caps_tokens_each_iteration() {
    let client = FakeClient::new([
        answer(vec![call("1", "test_function", "value1")]),
        answer(vec![call("2", "test_function", "value2")]),
        say("done"),
    ]);
    let tool = tool("test_function", &["arg1"], |arguments| {
        format!(
            "Processed {}. {}",
            arg(arguments, "arg1"),
            "result ".repeat(120)
        )
    });
    let play = Play::new(&client, options(std::slice::from_ref(&tool)))
        .messages(vec![Message::user("hello ".repeat(160))])
        .config(|config| {
            config.limits.model_calls = 3;
            config.compaction = Compaction::new(Budget(500));
        });
    let response = play.whole().await.unwrap().response;
    assert_eq!(response.messages.last().unwrap().text(), "done");
    assert_eq!(tool.call_count(), 2);
    let requests = client.requests();
    let counts: Vec<u64> = requests
        .iter()
        .map(|request| tokens(request.messages.visible()))
        .collect();
    assert_eq!(counts.len(), 3);
    assert!(
        counts.iter().all(|count| (1..=500).contains(count)),
        "{counts:?}"
    );
    assert_eq!(response.messages.len(), 5, "the caller gets all messages");
}

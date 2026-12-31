//! Compaction, and the limits of the tokens.

use std::sync::{Arc, Mutex};

use agent_framework_agent::SessionHistory;
use agent_framework_core::transcript::{CharacterEstimate, MessageList};
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, CompactionStrategy, HistoryStore as _};
use agent_framework_harness::HarnessBuilder;
use agent_framework_testkit::FakeClient;

use crate::harness::{OUTPUT, bare, harness, ids, talk};
use crate::talk::Talk;

/// A strategy that writes how many messages it saw.
#[derive(Clone, Default)]
struct Watch(Arc<Mutex<Vec<usize>>>);

impl Watch {
    fn seen(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

impl CompactionStrategy for Watch {
    fn name(&self) -> &'static str {
        "Watch"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        self.0.lock().unwrap().push(messages.entries().len());
        Box::pin(std::future::ready(Ok(false)))
    }
}

fn has_provider(harness: HarnessBuilder) -> bool {
    ids(&harness.build().unwrap()).contains(&"compaction")
}

#[test]
fn test_create_harness_agent_disable_compaction() {
    assert!(!has_provider(harness().without_compaction()));
}

#[test]
fn test_create_harness_agent_no_token_params_disables_compaction() {
    assert!(!has_provider(bare(&FakeClient::default())));
}

#[test]
fn test_create_harness_agent_no_token_params_skips_max_tokens_option() {
    let agent = bare(&FakeClient::default()).build().unwrap();
    assert_eq!(agent.options().max_tokens, None);
    assert_eq!(
        harness().build().unwrap().options().max_tokens,
        Some(OUTPUT)
    );
}

/// Two runs, so that there is a history the second time.
async fn two_runs(change: impl FnOnce(HarnessBuilder) -> HarnessBuilder) -> Talk {
    let talk = talk(change);
    talk.says("one").goes("1").await;
    talk.says("two").goes("2").await;
    talk
}

#[tokio::test]
async fn test_create_harness_agent_custom_before_strategy_wires_compaction_strategy_without_tokens()
{
    let watch = Watch::default();
    let strategy = Arc::new(watch.clone());
    let talk = two_runs(|harness| harness.compact_requests(strategy)).await;
    assert_eq!(*watch.0.lock().unwrap(), [1, 3]);
    assert!(!ids(&talk.agent).contains(&"compaction"));
}

#[tokio::test]
async fn test_create_harness_agent_disable_compaction_overrides_custom_before_strategy() {
    let watch = Watch::default();
    let strategy = Arc::new(watch.clone());
    let talk = two_runs(|harness| harness.compact_requests(strategy).without_compaction()).await;
    assert_eq!(watch.seen(), 0);
    assert!(!ids(&talk.agent).contains(&"compaction"));
}

/// It works on the stored history after each run, and never on a request.
#[tokio::test]
async fn test_create_harness_agent_custom_after_strategy_enables_compaction_without_tokens() {
    let watch = Watch::default();
    let strategy = Arc::new(watch.clone());
    let talk = two_runs(|harness| harness.compact_history(strategy)).await;
    assert!(ids(&talk.agent).contains(&"compaction"));
    assert_eq!(*watch.0.lock().unwrap(), [2, 4]);
}

/// One strategy of the program takes the place of the usual one only in its own phase.
#[tokio::test]
async fn test_create_harness_agent_default_tokens_split_compaction_phases() {
    let watch = Watch::default();
    let strategy = Arc::new(watch.clone());
    let long = small(|harness| harness.compact_history(strategy));
    seed(&long, 20).await;
    long.says("ok").goes("final question").await;
    assert!(long.last_request().len() < 41);
    assert_eq!(*watch.0.lock().unwrap(), [42]);
    assert!(has_provider(harness()));
}

/// A conversation in a small window.
fn small(change: impl FnOnce(HarnessBuilder) -> HarnessBuilder) -> Talk {
    talk(|harness| {
        let harness = harness.max_context_window_tokens(2_000);
        let harness = harness.max_output_tokens(500);
        change(harness.tokenizer(Arc::new(CharacterEstimate)))
    })
}

/// Puts a long history into the session.
async fn seed(talk: &Talk, turns: usize) {
    let turn = |number: usize| {
        let long = |name: &str| format!("{name}{number} ").repeat(50);
        [Message::user(long("u")), Message::assistant(long("a"))]
    };
    let messages = Vec::from_iter((0..turns).flat_map(turn));
    let history = SessionHistory::new();
    history.save(&talk.session, &messages).await.unwrap();
}

#[tokio::test]
async fn test_before_strategy_compaction_fires_on_loaded_history_under_per_service_call_persistence()
 {
    let control = small(HarnessBuilder::without_compaction);
    seed(&control, 20).await;
    control.says("ok").goes("final question").await;
    assert_eq!(control.last_request().len(), 41);

    let compact = small(|harness| harness);
    seed(&compact, 20).await;
    compact.says("ok").goes("final question").await;
    let request = compact.last_request();
    assert!(request.len() < 41, "{}", request.len());
    assert_eq!(request.last().unwrap().text(), "final question");
}

#[tokio::test]
async fn test_before_strategy_compaction_multi_turn_keeps_persisted_history_coherent() {
    let talk = small(|harness| harness);
    seed(&talk, 15).await;
    talk.says("ok").goes("first question").await;
    talk.says("ok").goes("second question").await;
    let requests = talk.client.requests();
    assert_eq!(requests.len(), 2);
    for request in requests {
        let visible = request.messages.visible().count();
        assert!(0 < visible && visible < 30, "{visible}");
    }
    let history = SessionHistory::new().load(&talk.session).await.unwrap();
    assert_eq!(history.len(), 34);
    let last: Vec<_> = history[30..].iter().map(Message::text).collect();
    assert_eq!(last, ["first question", "ok", "second question", "ok"]);
}

fn refusal(harness: HarnessBuilder) -> String {
    harness.build().err().unwrap().to_string()
}

#[test]
fn test_create_harness_agent_rejects_invalid_context_tokens() {
    let text = refusal(
        harness()
            .max_context_window_tokens(0)
            .max_output_tokens(100),
    );
    assert!(
        text.contains("max_context_window_tokens must be positive"),
        "{text}"
    );
}

#[test]
fn test_create_harness_agent_rejects_non_positive_output_tokens() {
    let text = refusal(
        harness()
            .max_context_window_tokens(1000)
            .max_output_tokens(0),
    );
    assert!(
        text.contains("max_output_tokens must be positive"),
        "{text}"
    );
}

#[test]
fn test_create_harness_agent_rejects_output_gte_context() {
    let text = refusal(
        harness()
            .max_context_window_tokens(1000)
            .max_output_tokens(1000),
    );
    assert!(
        text.contains("max_output_tokens must be less than"),
        "{text}"
    );
}

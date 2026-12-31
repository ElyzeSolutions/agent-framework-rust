use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_compaction::{
    AgentTriggeredCompactionStrategy, CONSUMED_KEY, SelectiveToolCallCompactionStrategy,
};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, CompactionStrategy};
use serde_json::json;

use crate::support::{
    REJECTED_KEY, assistant, compact, hidden, model, named_call, result, texts, user,
};

const REQUESTED: &str = "Compaction requested.";

/// Counts its calls and changes nothing.
#[derive(Clone)]
struct Recording {
    calls: Arc<AtomicUsize>,
    changed: bool,
}

impl Recording {
    fn new(changed: bool) -> Self {
        Self {
            calls: Arc::default(),
            changed,
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }
}

impl CompactionStrategy for Recording {
    fn name(&self) -> &'static str {
        "Recording"
    }

    fn compact<'a>(&'a self, _: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Box::pin(async { Ok(self.changed) })
    }
}

/// The strategy around `inner`, and `inner` to ask it for its calls.
fn recorded(changed: bool) -> (AgentTriggeredCompactionStrategy, Recording) {
    let inner = Recording::new(changed);
    (
        AgentTriggeredCompactionStrategy::new(inner.clone()).unwrap(),
        inner,
    )
}

fn without_tools(keep_last: usize) -> AgentTriggeredCompactionStrategy {
    AgentTriggeredCompactionStrategy::new(SelectiveToolCallCompactionStrategy::new(keep_last))
        .unwrap()
}

fn request(call_id: &str) -> Vec<Message> {
    vec![
        named_call(call_id, "compact_context", json!({})),
        result(call_id, REQUESTED),
    ]
}

fn work(call_id: &str) -> Vec<Message> {
    vec![
        named_call(call_id, "work_tool", json!({})),
        result(call_id, "work result"),
    ]
}

fn plain_call(call_id: &str, name: &str) -> Content {
    Content::function_call(call_id, name, "{}")
}

fn list(parts: impl IntoIterator<Item = Vec<Message>>) -> MessageList {
    MessageList::from(parts.into_iter().flatten().collect::<Vec<_>>())
}

#[tokio::test]
async fn test_agent_triggered_compaction_runs_only_after_completed_trigger() {
    let (strategy, inner) = recorded(true);
    let reason = json!({"reason": "planning complete"});
    let call = named_call("compact-1", strategy.tool().name(), reason);
    let mut messages = MessageList::from(vec![user("plan"), call]);

    assert!(!compact(&strategy, &mut messages).await);
    assert_eq!(inner.calls(), 0);

    messages.push(result("compact-1", REQUESTED));

    assert!(compact(&strategy, &mut messages).await);
    assert_eq!(inner.calls(), 1);
    assert_eq!(hidden(&messages), [false; 3]);
    assert!(!compact(&strategy, &mut messages).await);
    assert_eq!(inner.calls(), 1);
}

#[tokio::test]
async fn test_agent_triggered_compaction_consumes_request_when_inner_strategy_is_noop() {
    let (strategy, inner) = recorded(false);
    let mut messages = list([request("compact-1")]);
    assert!(!compact(&strategy, &mut messages).await);
    assert!(!compact(&strategy, &mut messages).await);
    assert_eq!(inner.calls(), 1);
}

#[tokio::test]
async fn test_agent_triggered_compaction_can_exclude_trigger_group() {
    let strategy = recorded(false).0.exclude_trigger(true);
    let mut messages = list([vec![user("keep working")], request("compact-1")]);
    assert!(compact(&strategy, &mut messages).await);
    assert_eq!(hidden(&messages), [false, true, true]);
}

#[tokio::test]
async fn test_agent_trigger_does_not_count_toward_tool_group_retention() {
    let mut messages = list([vec![user("work")], work("work-1"), request("compact-1")]);
    assert!(!compact(&without_tools(1), &mut messages).await);
    assert_eq!(hidden(&messages), [false; 5]);
}

#[tokio::test]
async fn test_agent_trigger_in_mixed_tool_batch_is_position_independent_and_retained() {
    for position in 0..3 {
        for hides_trigger in [false, true] {
            let strategy = without_tools(0).exclude_trigger(hides_trigger);
            let mut calls = vec![("work-a", "work_a"), ("work-b", "work_b")];
            calls.insert(position, ("compact-1", strategy.tool().name()));
            let results = calls
                .iter()
                .map(|(id, name)| Content::function_result(*id, format!("{name} result")));
            let results = Message::tool(results.collect());
            let calls = calls
                .iter()
                .map(|(id, name)| plain_call(id, name))
                .collect();
            let mut messages = list([
                vec![
                    user("work"),
                    named_call("old-work", "old_work", json!({})),
                    result("old-work", "old result"),
                ],
                vec![model(calls), results],
            ]);

            assert!(compact(&strategy, &mut messages).await);
            assert_eq!(hidden(&messages), [false, true, true, false, false]);
        }
    }
}

#[tokio::test]
async fn test_agent_trigger_in_mixed_search_batch_is_retained() {
    let strategy = without_tools(0).exclude_trigger(true);
    let query = json!({"query": "latest"}).as_object().cloned().unwrap();
    let mut messages = list([
        vec![
            user("work"),
            named_call("old-work", "old_work", json!({})),
            result("old-work", "old result"),
        ],
        vec![
            model(vec![
                plain_call("compact-1", strategy.tool().name()),
                Content::search_call("search-1", "web_search", query),
            ]),
            Message::tool(vec![
                Content::function_result("compact-1", REQUESTED),
                Content::search_result("search-1", "web_search", "search result"),
            ]),
        ],
    ]);

    assert!(compact(&strategy, &mut messages).await);
    assert_eq!(hidden(&messages), [false, true, true, false, false]);
}

/// Removes hidden messages from the list.
struct RemovesHidden;

impl CompactionStrategy for RemovesHidden {
    fn name(&self) -> &'static str {
        "RemovesHidden"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        messages.entries_mut().retain(|entry| !entry.is_excluded());
        Box::pin(async { Ok(true) })
    }
}

#[tokio::test]
async fn test_list_mutating_strategy_restores_mixed_trigger_batch_only() {
    let strategy = AgentTriggeredCompactionStrategy::new(RemovesHidden)
        .unwrap()
        .exclude_trigger(true);
    let trigger = strategy.tool().name();
    let mut messages = MessageList::from(vec![
        assistant("already excluded").with_property("_excluded", true),
        user("work"),
        model(vec![
            Content::text("mixed"),
            plain_call("work-1", "work_tool"),
            plain_call("compact-1", trigger),
        ]),
        Message::tool(vec![
            Content::function_result("work-1", "work result"),
            Content::function_result("compact-1", REQUESTED),
        ]),
    ]);

    assert!(compact(&strategy, &mut messages).await);

    assert_eq!(texts(&messages), ["work", "mixed", ""]);
    assert_eq!(hidden(&messages), [false; 3]);
}

#[tokio::test]
async fn test_successive_triggers_do_not_consume_tool_group_retention() {
    let strategy = without_tools(2);
    let mut messages = list([
        vec![user("work")],
        work("work-1"),
        work("work-2"),
        request("compact-1"),
    ]);
    assert!(!compact(&strategy, &mut messages).await);

    for message in [work("work-3"), request("compact-2")].concat() {
        messages.push(message);
    }

    assert!(compact(&strategy, &mut messages).await);
    let mut expected = [false; 11];
    expected[1..3].fill(true);
    assert_eq!(hidden(&messages), expected);
}

struct Failing;

impl CompactionStrategy for Failing {
    fn name(&self) -> &'static str {
        "Failing"
    }

    fn compact<'a>(&'a self, _: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async { Err(Error::new(ErrorKind::Other, "compaction failed")) })
    }
}

#[tokio::test]
async fn test_agent_triggered_compaction_restores_request_when_inner_strategy_fails() {
    let strategy = AgentTriggeredCompactionStrategy::new(Failing).unwrap();
    let mut messages = list([request("compact-1")]);

    let error = strategy.compact(&mut messages).await.unwrap_err();

    assert_eq!(error.message(), "compaction failed");
    assert_eq!(hidden(&messages), [false; 2]);
    let call = &messages.entries()[0].message.contents[0];
    assert!(!call.additional_properties.contains_key(CONSUMED_KEY));
}

#[tokio::test]
async fn test_composed_trigger_tools_each_execute_once() {
    for reversed in [false, true] {
        let (first, first_inner) = recorded(false);
        let (second, second_inner) = recorded(false);
        let first = first.with_tool_name("compact_first").unwrap();
        let second = second.with_tool_name("compact_second").unwrap();
        let mut messages = MessageList::from(vec![
            user("work"),
            model(vec![
                plain_call("first", first.tool().name()),
                plain_call("second", second.tool().name()),
            ]),
            Message::tool(vec![
                Content::function_result("first", "First compaction requested."),
                Content::function_result("second", "Second compaction requested."),
            ]),
        ]);
        let order = if reversed {
            [&second, &first]
        } else {
            [&first, &second]
        };
        for order in [order, [&first, &second]] {
            for strategy in order {
                assert!(!compact(strategy, &mut messages).await);
            }
            assert_eq!([first_inner.calls(), second_inner.calls()], [1, 1]);
        }
    }
}

#[tokio::test]
async fn test_agent_triggered_compaction_ignores_trigger_outside_latest_group() {
    let (strategy, inner) = recorded(true);
    let mut messages = list([request("compact-1"), vec![assistant("continued")]]);
    assert!(!compact(&strategy, &mut messages).await);
    assert_eq!(inner.calls(), 0);
}

#[tokio::test]
async fn test_agent_triggered_compaction_uses_terminal_result_for_nonadjacent_group_recency() {
    let (strategy, inner) = recorded(true);
    let mut messages = MessageList::from(vec![
        user("work"),
        named_call("compact-1", strategy.tool().name(), json!({})),
        assistant("intervening context"),
        result("compact-1", REQUESTED),
    ]);
    assert!(compact(&strategy, &mut messages).await);
    assert_eq!(inner.calls(), 1);
}

#[tokio::test]
async fn test_agent_triggered_compaction_ignores_rejected_approval_result() {
    let (strategy, inner) = recorded(true);
    let refusal = Content::function_result(
        "compact-1",
        "Error: Tool call invocation was rejected by user.",
    );
    let mut messages = MessageList::from(vec![
        named_call("compact-1", strategy.tool().name(), json!({})),
        Message::tool(vec![refusal.with_property(REJECTED_KEY, true)]),
    ]);
    assert!(!compact(&strategy, &mut messages).await);
    assert_eq!(inner.calls(), 0);
}

#[test]
fn test_agent_triggered_compaction_tool_describes_reason_parameter() {
    let (strategy, _) = recorded(true);
    let spec = strategy.tool().spec();
    assert_eq!(
        spec.parameters["properties"]["reason"]["description"],
        "Why the agent is requesting compaction before the next model call."
    );
    assert!(spec.description.contains("Call this tool by itself"));
    assert!(spec.description.contains("do not call it in parallel"));
}

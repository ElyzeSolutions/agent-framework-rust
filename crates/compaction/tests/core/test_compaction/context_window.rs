use agent_framework_compaction::{ContextWindowCompactionStrategy, reason};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Message, Role};
use tracing::Level;

use crate::support::logs::{at, logs_of};
use crate::support::{assistant, call, compact, has_call, result, system, texts, user, visible};

fn window(tokens: u64, output: u64) -> ContextWindowCompactionStrategy {
    ContextWindowCompactionStrategy::new(tokens, output).unwrap()
}

/// One question with a tool call for each result.
fn questions(results: &[String]) -> Vec<Message> {
    let mut messages = vec![system("sys")];
    for (index, text) in results.iter().enumerate() {
        let number = index + 1;
        let id = format!("c{number}");
        messages.extend([user(&format!("u{number}")), call(&id), result(&id, text)]);
    }
    messages
}

#[tokio::test]
async fn test_context_window_strategy_noop_under_threshold() {
    let mut list = MessageList::from(vec![system("sys"), user("hello"), assistant("hi")]);
    assert!(!compact(&window(1000, 200), &mut list).await);
    assert_eq!(visible(&list).len(), 3);
}

#[tokio::test]
async fn test_context_window_strategy_tool_eviction_triggers_at_threshold() {
    // The room is 19,800 tokens. Five results of 2,000 tokens are above one half and below 80 %.
    let mut list = MessageList::from(questions(&vec!["x".repeat(8000); 5]));
    let strategy = window(20_000, 200).keep_last_tool_call_groups(2);
    assert!(compact(&strategy, &mut list).await);
    let texts = texts(&list);
    assert_eq!(
        texts
            .iter()
            .filter(|text| text.contains("[Tool results:"))
            .count(),
        3
    );
    let reasons = list
        .entries()
        .iter()
        .map(|entry| entry.marks.exclude_reason.as_deref());
    assert!(
        !reasons
            .into_iter()
            .any(|found| found == Some(reason::TRUNCATION))
    );
}

#[tokio::test]
async fn test_context_window_strategy_does_not_truncate_between_thresholds_without_tools() {
    let messages = vec![user(&"u ".repeat(500)), assistant(&"a ".repeat(500))];
    let mut list = MessageList::from(messages);
    assert!(!compact(&window(1000, 100), &mut list).await);
    assert_eq!(visible(&list).len(), 2);
}

#[tokio::test]
async fn test_context_window_strategy_truncation_triggers_above_80_pct() {
    let mut list = MessageList::from(vec![
        system("sys"),
        user(&"u1 ".repeat(400)),
        assistant(&"a1 ".repeat(400)),
        user(&"u2 ".repeat(400)),
        assistant(&"a2 ".repeat(400)),
    ]);
    assert!(compact(&window(1000, 100), &mut list).await);
    let left = visible(&list);
    assert_eq!(left[0].role, Role::SYSTEM);
    assert!(left.len() < 5);
}

#[test]
fn test_context_window_strategy_can_preserve_first_user_group() {
    let [original, latest] = ["original ", "latest "].map(|text| text.repeat(400));
    let messages = vec![
        user(&original),
        assistant(&"old answer ".repeat(400)),
        user(&latest),
    ];
    let mut list = MessageList::from(messages);
    let strategy = window(1000, 100).preserve_first_user_group(true);

    let (changed, lines) = logs_of(compact(&strategy, &mut list));

    assert!(changed);
    assert_eq!(texts(&list), [original, latest]);
    let warnings = at(&lines, Level::WARN);
    let number = |name: &str| warnings[0].fields[name].parse::<u64>().unwrap();
    assert!(number("compaction_included_tokens_after") > number("compaction_input_budget_tokens"));
}

#[tokio::test]
async fn test_context_window_strategy_keep_last_tool_call_groups_respected() {
    let results = ["r1 ", "r2 ", "r3 "].map(|text| text.repeat(200));
    let mut list = MessageList::from(questions(&results));
    let strategy = window(1000, 100).keep_last_tool_call_groups(1);
    assert!(compact(&strategy, &mut list).await);
    let left = visible(&list);
    assert!(left.iter().any(|message| has_call(message, "c3")));
    assert!(!left.iter().any(|message| has_call(message, "c1")));
}

#[test]
fn test_context_window_strategy_validates_thresholds() {
    let create = ContextWindowCompactionStrategy::new;
    let parts = |tools, truncation| window(1000, 100).with_thresholds(tools, truncation);
    for (strategy, text) in [
        (create(0, 0), "max_context_window_tokens must be positive"),
        (create(1000, 1000), "max_output_tokens must be >= 0"),
        (parts(0.0, 0.8), "tool_eviction_threshold must be in"),
        (
            parts(0.8, 0.5),
            "truncation_threshold must be >= tool_eviction_threshold",
        ),
    ] {
        let error = strategy.err().unwrap();
        assert!(error.message().contains(text));
    }
}

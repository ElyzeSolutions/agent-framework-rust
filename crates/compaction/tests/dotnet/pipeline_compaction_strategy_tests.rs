use std::sync::{Arc, Mutex};

use agent_framework_compaction::{Groups, TokenBudgetComposedStrategy, from_groups};
use agent_framework_core::CompactionStrategy;
use agent_framework_core::transcript::{GroupKind, MessageList};
use agent_framework_core::types::Message;

use crate::talk::{Words, compact, hidden, texts};

/// The names of the strategies that ran, in their order.
type Log = Arc<Mutex<Vec<&'static str>>>;

fn step(name: &'static str, log: &Log, rule: fn(&mut Groups<'_>)) -> Arc<dyn CompactionStrategy> {
    let log = Arc::clone(log);
    Arc::new(from_groups(name, move |groups: &mut Groups<'_>| {
        log.lock().unwrap().push(name);
        rule(groups);
    }))
}

fn nothing(_: &mut Groups<'_>) {}

fn oldest(groups: &mut Groups<'_>, count: usize) {
    let talk = groups
        .visible()
        .filter(|group| group.kind() != GroupKind::System);
    let oldest: Vec<_> = talk.take(count).map(|group| group.index()).collect();
    for index in oldest {
        groups.exclude(index, "oldest");
    }
}

fn oldest_one(groups: &mut Groups<'_>) {
    oldest(groups, 1);
}

fn oldest_two(groups: &mut Groups<'_>) {
    oldest(groups, 2);
}

fn pipeline(budget: u64, steps: Vec<Arc<dyn CompactionStrategy>>) -> TokenBudgetComposedStrategy {
    TokenBudgetComposedStrategy::new(budget, Arc::new(Words), steps)
}

fn talk() -> MessageList {
    MessageList::from(vec![Message::user("Hello"), Message::assistant("Hi!")])
}

#[tokio::test]
async fn compact_async_empty_pipeline_returns_false_async() {
    let mut list = MessageList::from(vec![Message::user("Hello")]);
    assert!(!compact(&pipeline(1_000, Vec::new()), &mut list).await);
    assert_eq!(hidden(&list), [0; 0]);
}

#[tokio::test]
async fn compact_async_returns_false_when_no_strategy_compacts_async() {
    let log = Log::default();
    let mut list = talk();
    // The two messages are above the budget, but the strategies of the pipeline and the last resort leave them alone.
    let pipeline = pipeline(1, vec![step("first", &log, nothing)]).pin(|_| true);
    assert!(!compact(&pipeline, &mut list).await);
    assert_eq!(*log.lock().unwrap(), ["first"]);
    assert_eq!(hidden(&list), [0; 0]);
}

#[tokio::test]
async fn compact_async_executes_all_strategies_in_order_async() {
    let log = Log::default();
    let steps = vec![step("first", &log, nothing), step("second", &log, nothing)];
    compact(&pipeline(1, steps), &mut talk()).await;
    assert_eq!(*log.lock().unwrap(), ["first", "second"]);
}

#[tokio::test]
async fn compact_async_returns_true_when_any_strategy_compacts_async() {
    let log = Log::default();
    let steps = vec![
        step("first", &log, nothing),
        step("second", &log, oldest_one),
    ];
    // One of the two messages fits, so only the second strategy changes something.
    let mut list = talk();
    assert!(compact(&pipeline(15, steps), &mut list).await);
    assert_eq!(texts(&list), ["Hi!"]);
    let reason = list.entries()[0].marks.exclude_reason.as_deref();
    assert_eq!(reason, Some("oldest"));
}

#[tokio::test]
async fn compact_async_continues_after_first_compaction_async() {
    let log = Log::default();
    let steps = || {
        vec![
            step("first", &log, oldest_one),
            step("second", &log, nothing),
        ]
    };
    // The list fits after the first strategy.
    compact(&pipeline(15, steps()), &mut talk()).await;
    assert_eq!(*log.lock().unwrap(), ["first"]);
    log.lock().unwrap().clear();
    compact(&pipeline(15, steps()).early_stop(false), &mut talk()).await;
    assert_eq!(*log.lock().unwrap(), ["first", "second"]);
    log.lock().unwrap().clear();
    // It does not fit after the first strategy.
    compact(&pipeline(1, steps()), &mut talk()).await;
    assert_eq!(*log.lock().unwrap(), ["first", "second"]);
}

#[tokio::test]
async fn compact_async_composes_strategies_end_to_end_async() {
    let log = Log::default();
    let steps = vec![
        step("first", &log, oldest_two),
        step("second", &log, oldest_two),
    ];
    let mut list = MessageList::from(vec![
        Message::system("You are helpful."),
        Message::user("Q1"),
        Message::assistant("A1"),
        Message::user("Q2"),
        Message::assistant("A2"),
        Message::user("Q3"),
    ]);
    // Each message has about 12 words of JSON text: two of them fit, four do not.
    assert!(compact(&pipeline(30, steps), &mut list).await);
    assert_eq!(texts(&list), ["You are helpful.", "Q3"]);
    assert_eq!(*log.lock().unwrap(), ["first", "second"]);
}

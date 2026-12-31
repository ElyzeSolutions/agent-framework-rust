//! Conditions on strategies.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use agent_framework_compaction::{
    Groups, SelectiveToolCallCompactionStrategy, SlidingWindowStrategy,
    ToolResultCompactionStrategy, Trigger, TruncationStrategy, from_groups, run_when,
};
use agent_framework_core::CompactionStrategy;
use agent_framework_core::transcript::{MessageList, Origin, Tokenizer, Transcript};
use agent_framework_core::types::{Content, Message, Role};

use crate::talk::{hidden, texts};

/// One token for each message.
struct Ones;

impl Tokenizer for Ones {
    fn count(&self, _: &str) -> u64 {
        1
    }
}

fn users(count: usize) -> MessageList {
    let messages = (0..count).map(|number| Message::user(number.to_string()));
    MessageList::from(messages.collect::<Vec<_>>())
}

fn calls(count: usize) -> MessageList {
    let one = |number: usize| {
        let id = format!("c{number}");
        [
            Message::new(
                Role::ASSISTANT,
                vec![Content::function_call(id.as_str(), "find", "{}")],
            ),
            Message::tool(vec![Content::function_result(id.as_str(), "found")]),
        ]
    };
    MessageList::from((0..count).flat_map(one).collect::<Vec<_>>())
}

#[test]
fn a_strategy_stops_as_soon_as_its_condition_is_false() {
    let mut list = users(10);
    let strategy = TruncationStrategy::to_last_groups(1).when(Trigger::messages_exceed(7));
    assert!(strategy.compact_now(&mut list));
    assert_eq!(hidden(list.entries()), [0, 1, 2]);
    assert!(!strategy.compact_now(&mut list));
}

#[test]
fn a_target_goes_further_than_the_condition() {
    let strategy = TruncationStrategy::to_last_groups(1)
        .when(Trigger::tokens_exceed(7))
        .until(Trigger::tokens_below(5))
        .with_tokenizer(Arc::new(Ones));
    let mut list = users(7);
    assert!(!strategy.compact_now(&mut list));
    let mut list = users(8);
    assert!(strategy.compact_now(&mut list));
    assert_eq!(list.visible().count(), 4);
}

#[test]
fn a_target_does_not_change_what_a_limit_counts() {
    // Without a tokenizer, the limit counts messages. The condition asks for tokens and gets an estimate.
    let strategy = TruncationStrategy::new(5, 2)
        .unwrap()
        .until(Trigger::tokens_below(1));
    let mut list = users(6);
    assert!(strategy.compact_now(&mut list));
    assert_eq!(list.visible().count(), 2);
}

#[test]
fn a_short_text_counts_before_the_next_step() {
    // Each step hides two messages and adds one, so three steps are necessary and not two.
    let strategy =
        ToolResultCompactionStrategy::new(0).until(Trigger::new(|groups: &Groups<'_>| {
            groups.visible_messages() <= 7
        }));
    let mut list = calls(5);
    assert!(strategy.compact_now(&mut list));
    assert_eq!(list.visible().count(), 7);
    let mut list = calls(5);
    let strategy = SelectiveToolCallCompactionStrategy::new(1).when(Trigger::groups_exceed(3));
    assert!(strategy.compact_now(&mut list));
    assert_eq!(hidden(list.entries()), [0, 1, 2, 3]);
}

#[test]
fn a_window_of_groups_stops_in_the_middle_of_a_turn() {
    let mut list = users(6);
    let strategy = SlidingWindowStrategy::new(1)
        .unwrap()
        .when(Trigger::groups_exceed(4));
    assert!(strategy.compact_now(&mut list));
    assert_eq!(hidden(list.entries()), [0, 1]);
}

#[tokio::test]
async fn any_strategy_can_wait_for_a_condition() {
    let runs = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&runs);
    let strategy = from_groups("first", move |groups: &mut Groups<'_>| {
        counted.fetch_add(1, Ordering::Relaxed);
        groups.exclude(0, "first");
    });
    let strategy = run_when(Trigger::messages_exceed(2), strategy);
    assert_eq!(strategy.name(), "first");
    let mut list = users(2);
    assert!(!strategy.compact(&mut list).await.unwrap());
    assert_eq!(runs.load(Ordering::Relaxed), 0);
    let mut transcript = Transcript::new();
    for message in users(3).visible() {
        transcript.push(message.clone(), Origin::Input);
    }
    let mut list = transcript.for_call();
    assert!(strategy.compact(&mut list).await.unwrap());
    assert_eq!(texts(&list), ["1", "2"]);
    // The decision is there for the run.
    assert!(!list.take_changes().is_empty());
}

#[test]
fn a_long_list_takes_linear_time() {
    let strategy = TruncationStrategy::to_last_groups(1)
        .when(Trigger::any([
            Trigger::turns_exceed(1),
            Trigger::groups_exceed(1),
            Trigger::has_tool_calls(),
        ]))
        .until(Trigger::never());
    let mut list = calls(20_000);
    let start = Instant::now();
    assert!(strategy.compact_now(&mut list));
    assert_eq!(list.visible().count(), 2);
    assert!(start.elapsed() < Duration::from_secs(20));
}

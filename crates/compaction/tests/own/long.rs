//! A long conversation stays fast.

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_framework_compaction::{
    ContextWindowCompactionStrategy, SelectiveToolCallCompactionStrategy, SlidingWindowStrategy,
    SummarizationStrategy, TokenBudgetComposedStrategy, ToolResultCompactionStrategy,
    TruncationStrategy, annotate,
};
use agent_framework_core::transcript::{CharacterEstimate, MessageList, Origin, Tokenizer};
use agent_framework_core::types::Message;

use crate::client::FakeClient;
use crate::talk::{answer, calls, model_call, run_of, thought, with};

/// A strategy that compares each message with each other one needs far more time, also on a slow computer.
const LIMIT: Duration = Duration::from_secs(5);

/// 1,000 turns with five messages each.
fn long_talk() -> Vec<Message> {
    let turn = |number: usize| {
        let id = format!("c{number}");
        [
            Message::user(format!("question {number}")),
            thought("I need the tool"),
            calls(&[&id]),
            answer(&id),
            Message::assistant(format!("answer {number}")),
        ]
    };
    (0..1_000).flat_map(turn).collect()
}

#[tokio::test]
async fn five_thousand_messages_are_fast_with_each_strategy() {
    let tokens = || Arc::new(CharacterEstimate);
    let summary = SummarizationStrategy::new(FakeClient::saying("a summary"));
    let all = [
        with(TruncationStrategy::new(100, 50).unwrap().by_turn()),
        with(
            TruncationStrategy::new(5_000, 1_000)
                .unwrap()
                .with_tokenizer(tokens()),
        ),
        with(SlidingWindowStrategy::new(20).unwrap()),
        with(SelectiveToolCallCompactionStrategy::new(5)),
        with(ToolResultCompactionStrategy::new(1)),
        with(summary.with_max_input_tokens(None).unwrap()),
        with(TokenBudgetComposedStrategy::new(
            1_000,
            tokens(),
            vec![Arc::new(ToolResultCompactionStrategy::new(1))],
        )),
        with(ContextWindowCompactionStrategy::new(20_000, 1_000).unwrap()),
    ];
    let start = Instant::now();
    for compaction in all {
        let mut run = run_of(long_talk());
        for _ in 0..3 {
            model_call(&mut run, &compaction).await;
        }
        assert!(
            run.entries()
                .iter()
                .any(agent_framework_core::transcript::Entry::is_excluded)
        );
    }
    assert!(start.elapsed() < LIMIT, "{:?}", start.elapsed());
}

#[test]
fn five_thousand_similar_messages_are_fast() {
    let twin = || Message {
        message_id: Some("same".to_owned()),
        ..Message::user("u")
    };
    let open: Vec<_> = (0..2_500)
        .flat_map(|_| [calls(&["same"]), Message::user("u")])
        .collect();
    let start = Instant::now();
    for messages in [
        vec![thought("only thoughts"); 5_000],
        vec![calls(&["same"]); 5_000],
        vec![answer("same"); 5_000],
        (0..5_000).map(|_| twin()).collect(),
        open,
    ] {
        let mut list = MessageList::from(messages);
        annotate(&mut list, Some(&CharacterEstimate));
        SlidingWindowStrategy::new(1)
            .unwrap()
            .compact_now(&mut list);
        list.push(answer("same"));
        annotate(&mut list, Some(&CharacterEstimate));
    }
    assert!(start.elapsed() < LIMIT, "{:?}", start.elapsed());
}

/// Counts its calls.
#[derive(Default)]
struct Counting(std::sync::atomic::AtomicUsize);

impl Tokenizer for Counting {
    fn count(&self, _: &str) -> u64 {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        10
    }
}

#[tokio::test]
async fn a_message_is_counted_one_time_in_a_run() {
    let counter = Arc::new(Counting::default());
    let strategy = TruncationStrategy::new(1_000_000, 1)
        .unwrap()
        .with_tokenizer(Arc::clone(&counter) as _);
    let compaction = with(strategy);
    let mut run = run_of(long_talk());
    for number in 0..10 {
        model_call(&mut run, &compaction).await;
        run.push(Message::user(format!("more {number}")), Origin::Run);
    }
    assert_eq!(counter.0.load(std::sync::atomic::Ordering::Relaxed), 5_009);
}

//! The work of a run grows with the length of the conversation, and not with its square.
//!
//! The tests count allocations: each copy, each text and each JSON value needs some. The number is the same on each machine and under
//! each load, and a time is not. A program that uses this counter needs its own allocator, so these tests are a program of their own.
#![cfg(test)]

mod work;

use agent_framework_compaction::{
    ContextWindowCompactionStrategy, SelectiveToolCallCompactionStrategy, SlidingWindowStrategy,
    TokenBudgetComposedStrategy, ToolResultCompactionStrategy, TruncationStrategy,
};
use agent_framework_core::transcript::CharacterEstimate;
use agent_framework_core::{Compaction, CompactionStrategy};
use std::sync::Arc;

use work::{Work, count};

type Strategy = Box<dyn Fn() -> Compaction>;

/// Counts at three lengths, each one twice the one before. The second step must cost about two times the first one.
///
/// Returns the allocations for one more unit of length.
#[track_caller]
fn each_unit(name: &str, first: usize, work: impl Fn(usize) -> Work) -> u64 {
    let [one, two, four] = [first, 2 * first, 4 * first].map(|length| count(&work(length)));
    let (step, next) = (two - one, four - two);
    let each = next / u64::try_from(2 * first).unwrap();
    println!("{name}: {one}, {two}, {four}; {each} for each");
    assert!(
        next <= step * 23 / 10,
        "{name}: it grows faster than its length: {one}, {two}, {four}"
    );
    each
}

/// The limit has room for two forms of a JSON object: `serde_json` can keep the order of the keys, and then it allocates a little more.
/// It has no room for the JSON of one more message.
#[track_caller]
fn at_most(name: &str, most: u64, each: u64) {
    assert!(
        each <= most,
        "{name}: {each} allocations for each one, and {most} were enough before"
    );
}

/// A run copies the older messages, but it makes no JSON of them. Four messages are one turn with a tool call.
#[test]
fn older_messages_are_only_copied() {
    let plain = each_unit("older messages", 200, Work::after);
    at_most("older messages", 24, plain);
    let with_tool = |messages| Work::after(messages).with_calls(1);
    let with_tool = each_unit("older messages, one tool call", 200, with_tool);
    at_most("older messages, one tool call", plain + 1, with_tool);
}

/// The history is loaded again for the second model call, so it is copied two times.
#[test]
fn older_messages_are_only_copied_when_each_call_is_saved() {
    let work = |messages| Work::after(messages).with_calls(1).saves_each_call();
    let each = each_unit("saves each call", 200, work);
    at_most("saves each call", 29, each);
    let each = each_unit("saves each call, with context", 200, |messages| {
        work(messages).with_context()
    });
    at_most("saves each call, with context", 30, each);
}

/// Compaction of the stored history looks at each message, and it makes no JSON of the ones that it leaves as they are.
#[test]
fn a_stored_history_with_hidden_messages_takes_linear_time() {
    let each = each_unit("hidden messages", 200, |messages| {
        Work::after(messages).hides_stored()
    });
    at_most("hidden messages", 115, each);
}

#[test]
fn compaction_takes_linear_time() {
    let budget = || {
        let steps: Vec<Arc<dyn CompactionStrategy>> =
            vec![Arc::new(ToolResultCompactionStrategy::new(5))];
        TokenBudgetComposedStrategy::new(2_000, Arc::new(CharacterEstimate), steps)
    };
    let window = || ContextWindowCompactionStrategy::new(3_000, 500).unwrap();
    let strategies: [(&str, u64, Strategy); 6] = [
        (
            "truncation",
            52,
            Box::new(|| Compaction::new(TruncationStrategy::new(40, 20).unwrap())),
        ),
        (
            "sliding window",
            52,
            Box::new(|| Compaction::new(SlidingWindowStrategy::new(10).unwrap())),
        ),
        (
            "old calls",
            52,
            Box::new(|| Compaction::new(SelectiveToolCallCompactionStrategy::new(5))),
        ),
        (
            "old results",
            75,
            Box::new(|| Compaction::new(ToolResultCompactionStrategy::new(5))),
        ),
        ("budget", 165, Box::new(move || Compaction::new(budget()))),
        ("window", 165, Box::new(move || Compaction::new(window()))),
    ];
    let mut problems = Vec::new();
    for (name, most, strategy) in strategies {
        let each = each_unit(name, 200, |messages| {
            Work::after(messages).with_compaction(strategy())
        });
        problems.extend((each > most).then(|| format!("{name}: {each} and not {most}")));
    }
    assert_eq!(problems, Vec::<String>::new());
}

/// The older calls of a run cost little in a later round: the request has them, and nothing else looks at them.
#[test]
fn a_run_with_many_rounds_takes_linear_time() {
    let each = each_unit("rounds", 20, |calls| Work::after(0).with_calls(calls));
    at_most("rounds", 620, each);
    let saved = |calls| Work::after(0).with_calls(calls).saves_each_call();
    // Each round loads the history of the run again. So a round costs more in a longer run, but only the copy.
    let [short, long] = [10, 40].map(|calls| count(&saved(calls)));
    assert!(long < 8 * short, "{short} for 10 rounds, {long} for 40");
}

#[test]
fn each_update_costs_the_same() {
    let each = each_unit("updates", 500, |updates| {
        Work::after(0).with_updates(updates)
    });
    at_most("updates", 40, each);
}

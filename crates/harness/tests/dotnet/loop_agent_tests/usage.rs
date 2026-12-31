//! The tokens of all rounds.

use agent_framework_core::types::{ChatResponse, Content, UsageDetails};
use agent_framework_harness::looping::{AgentLoop, LoopRound};
use agent_framework_testkit::{AgentPlayed, answer, say};

use super::{talk, texts};
use crate::talk::{approvals, empty_call};

fn counts(all: &[(&'static str, i64)]) -> UsageDetails {
    let empty = UsageDetails::new();
    all.iter()
        .fold(empty, |usage, (name, count)| usage.with(*name, *count))
}

fn tokens(input: i64, output: i64) -> UsageDetails {
    counts(&[
        (UsageDetails::INPUT, input),
        (UsageDetails::OUTPUT, output),
        (UsageDetails::TOTAL, input + output),
    ])
}

fn with_usage(mut answer: ChatResponse, usage: Option<UsageDetails>) -> ChatResponse {
    answer.usage_details = usage;
    answer
}

/// As many rounds as there are counts.
async fn run(
    change: impl FnOnce(AgentLoop) -> AgentLoop,
    all: &[Option<UsageDetails>],
) -> AgentPlayed {
    let last = u32::try_from(all.len()).unwrap();
    let agent_loop = AgentLoop::new(move |round: &LoopRound| round.number < last);
    let talk = talk(change(agent_loop).hide_input());
    for (number, usage) in (1..).zip(all) {
        let text = say(format!("iteration {number}"));
        talk.then(with_usage(text, usage.clone()));
    }
    let played = talk.run("go").await;
    assert_eq!(talk.client.calls(), all.len());
    played
}

fn sum(played: &AgentPlayed) -> Option<UsageDetails> {
    played.response().usage_details.clone()
}

fn three() -> [Option<UsageDetails>; 3] {
    [(10, 1), (20, 2), (30, 3)].map(|(input, output)| Some(tokens(input, output)))
}

#[tokio::test]
async fn run_async_multiple_iterations_aggregates_usage_across_iterations_async() {
    let played = run(|all| all, &three()).await;
    assert_eq!(sum(&played), Some(tokens(60, 6)));
}

#[tokio::test]
async fn run_async_multiple_iterations_aggregates_all_provider_reported_counters_async() {
    let all = |factor: i64| {
        counts(&[
            (UsageDetails::INPUT, 10 * factor),
            (UsageDetails::CACHE_READ, 4 * factor),
            (UsageDetails::REASONING, 2 * factor),
            ("own_counter", 7 * factor),
        ])
    };
    let played = run(|all| all, &[Some(all(1)), Some(all(2))]).await;
    assert_eq!(sum(&played), Some(all(3)));
}

#[tokio::test]
async fn run_async_some_iterations_without_usage_aggregates_reported_usage_only_async() {
    let only_input = |count| Some(counts(&[(UsageDetails::INPUT, count)]));
    let played = run(|all| all, &[only_input(5), None, only_input(7)]).await;
    let usage = sum(&played).unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(12));
    assert_eq!(usage.get(UsageDetails::OUTPUT), None);
}

#[tokio::test]
async fn run_async_aggregated_transcript_returns_full_transcript_when_no_usage_reported_async() {
    let played = run(|all| all, &[None, None]).await;
    assert_eq!(sum(&played), None);
    assert_eq!(texts(&played), ["iteration 1", "iteration 2"]);
}

#[tokio::test]
async fn run_async_aggregated_transcript_does_not_duplicate_usage_into_messages_async() {
    let played = run(|all| all, &three()).await;
    let messages = played.response().messages.iter();
    let mut contents = messages.flat_map(|message| &message.contents);
    assert!(!contents.any(|content| content.type_name() == "usage"));
}

/// Only with this setting. Python, and Rust without it, give the tokens of the last round.
#[tokio::test]
async fn run_async_last_response_only_still_aggregates_usage_across_iterations_async() {
    let last = run(AgentLoop::only_last_answer, &three()).await;
    assert_eq!(sum(&last), Some(tokens(30, 3)));
    let all = run(|all| all.only_last_answer().count_all_rounds(), &three()).await;
    assert_eq!(texts(&all), ["iteration 3"]);
    assert_eq!(sum(&all), Some(tokens(60, 6)));
}

#[tokio::test]
async fn run_async_always_continue_stops_at_global_cap_and_aggregates_usage_async() {
    let talk = talk(AgentLoop::new(|_: &LoopRound| true).max_rounds(3));
    for usage in three() {
        talk.then(with_usage(say("ack"), usage));
    }
    let played = talk.run("go").await;
    assert_eq!(talk.client.calls(), 3);
    assert_eq!(sum(&played), Some(tokens(60, 6)));
}

#[tokio::test]
async fn run_async_pending_approval_request_on_later_iteration_aggregates_usage_async() {
    let talk = talk(AgentLoop::new(|_: &LoopRound| true).max_rounds(5));
    let request = Content::approval_request("r1", empty_call("c1", "write"));
    talk.then(with_usage(say("ack"), Some(tokens(10, 1))))
        .then(with_usage(answer(vec![request]), Some(tokens(20, 2))));
    let played = talk.run("go").await;
    assert_eq!(talk.client.calls(), 2);
    assert_eq!(approvals(&played).len(), 1);
    assert_eq!(sum(&played), Some(tokens(30, 3)));
}

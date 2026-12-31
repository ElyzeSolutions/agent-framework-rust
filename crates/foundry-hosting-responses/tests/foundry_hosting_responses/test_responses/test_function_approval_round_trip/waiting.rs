//! What the agent says behind a question waits until the run ends.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponseUpdate, Content, Error, ErrorKind, MergeMode};
use agent_framework_foundry_hosting_responses::HistorySource;
use agent_framework_testkit::{Act, ActingAgent, agent_update};
use serde_json::json;
use tokio::sync::Semaphore;

use crate::support::approvals::{asks, question};
use crate::support::models::kept;
use crate::support::{Caller, Reply, agent, content, text};

/// The most updates and bytes that wait.
const MOST: usize = 4096;
const LARGEST: usize = 4 * 1024 * 1024;

fn usage(input: u64, output: u64) -> Content {
    let counts = json!({"input_token_count": input, "output_token_count": output});
    content(json!({"type": "usage", "usage_details": counts}))
}

fn update(contents: Vec<Content>) -> AgentResponseUpdate {
    agent_update(None, contents)
}

/// Asks a question and counts tokens in the same update, and gives these updates after it.
fn asked(more: Vec<AgentResponseUpdate>) -> Vec<AgentResponseUpdate> {
    let first = update(vec![question("deferred-approval"), usage(2, 1)]);
    std::iter::once(first).chain(more).collect()
}

fn asker(act: Act) -> ActingAgent {
    agent(asks(vec![question("deferred-approval")], act))
}

async fn say(agent: &ActingAgent, is_stream: bool, is_stored: bool) -> Reply {
    let (host, _) = kept(agent.clone(), HistorySource::Agent);
    let more = json!({"store": is_stored});
    Caller::local(host).say_with("Hello", is_stream, more).await
}

fn assert_counts(reply: &Reply, input: u64, output: u64) {
    let usage = &reply.answer()["usage"];
    assert_eq!(usage["input_tokens"], input, "{usage}");
    assert_eq!(usage["output_tokens"], output, "{usage}");
}

fn size(updates: &[AgentResponseUpdate]) -> usize {
    let sizes = updates
        .iter()
        .map(|it| serde_json::to_vec(it).unwrap().len());
    sizes.sum()
}

/// Updates that are as large as possible together, and some bytes more. The last one also counts tokens.
fn large(more: usize) -> Vec<AgentResponseUpdate> {
    let updates =
        |letters: usize| asked(vec![update(vec![text(&"x".repeat(letters)), usage(5, 3)])]);
    updates(LARGEST - size(&updates(0)) + more)
}

/// As many updates as possible, and some more. The last one also counts tokens.
fn many(more: usize) -> Vec<AgentResponseUpdate> {
    let mut updates = vec![update(vec![]); MOST - 2 + more];
    updates.push(update(vec![usage(5, 3)]));
    asked(updates)
}

/// Python also fails for a value that has no JSON form. No content here can have one.
#[tokio::test]
async fn test_deferred_approval_failure_keeps_observed_usage() {
    let last = || vec![update(vec![usage(5, 3)])];
    let broken = Error::new(ErrorKind::Agent, "agent failed");
    let cases = [
        (Act::Break(asked(last()), broken), true, (7, 4)),
        (Act::Stream(asked(last())), false, (2, 1)),
        (Act::Stream(many(1)), true, (7, 4)),
        (Act::Stream(large(1)), true, (7, 4)),
    ];
    for (act, is_stored, (input, output)) in cases {
        for is_stream in [false, true] {
            let agent = asker(act.clone());
            let reply = say(&agent, is_stream, is_stored).await;
            assert_eq!(reply.answer()["status"], "failed");
            assert_counts(&reply, input, output);
            assert!(reply.questions().is_empty());
            assert_eq!((agent.requests().len(), agent.open_runs()), (1, 0));
        }
    }
}

#[tokio::test]
async fn test_partial_deferred_publication_counts_usage_once() {
    let mut other = text("different");
    other.merge_mode = Some(MergeMode::Replace);
    let updates = asked(vec![
        update(vec![text("first"), usage(5, 2)]),
        update(vec![other, usage(7, 3)]),
    ]);
    for is_stream in [false, true] {
        let reply = say(&asker(Act::Stream(updates.clone())), is_stream, true).await;
        reply.assert_failed("divergent replacement text snapshot");
        assert_counts(&reply, 14, 6);
    }
}

async fn assert_limit(updates: Vec<AgentResponseUpdate>, is_stream: bool, is_over: bool) {
    let agent = asker(Act::Stream(updates));
    let reply = say(&agent, is_stream, true).await;
    assert_eq!(agent.open_runs(), 0);
    if is_over {
        reply.assert_failed("Deferred approval output exceeds");
        assert!(reply.questions().is_empty());
    } else {
        reply.complete();
        reply.question();
    }
}

#[tokio::test]
async fn test_deferred_approval_output_has_count_and_byte_limits() {
    for is_over in [false, true] {
        assert_limit(many(usize::from(is_over)), true, is_over).await;
        assert_limit(large(usize::from(is_over)), true, is_over).await;
    }
}

#[tokio::test]
async fn test_deferred_approval_output_enforces_default_limits() {
    for is_over in [false, true] {
        assert_limit(many(usize::from(is_over)), false, is_over).await;
        assert_limit(large(usize::from(is_over)), false, is_over).await;
    }
}

#[tokio::test]
async fn test_deferred_approval_limit_closes_an_unending_stream() {
    for is_stream in [false, true] {
        let endless = Act::Endless(Box::new(update(vec![])));
        let gate = Arc::new(Semaphore::new(1));
        let agent = asker(Act::Gate(asked(vec![]), gate, Box::new(endless)));
        let reply = say(&agent, is_stream, true).await;
        reply.assert_failed("update-count limit");
        assert_eq!(agent.open_runs(), 0);
        assert!(reply.questions().is_empty());
    }
}

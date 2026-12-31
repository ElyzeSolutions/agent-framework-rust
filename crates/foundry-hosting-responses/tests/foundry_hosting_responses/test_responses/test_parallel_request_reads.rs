//! What the host reads before a run.

use std::sync::Arc;

use agent_framework_agent::SessionHistory;
use agent_framework_core::History;
use agent_framework_core::types::{Error, ErrorKind, Message};
use agent_framework_foundry_hosting::{StoreError, StoreErrorKind};
use agent_framework_foundry_hosting_responses::HistorySource;
use agent_framework_testkit::ActingAgent;
use serde_json::Value;

use crate::support::models::{chat, heard, kept, recording};
use crate::support::stores::Faulty;
use crate::support::{Caller, agent, answers, input_of, stream, text, turns};

fn texts(messages: &[Value]) -> Vec<&str> {
    let texts = messages.iter().map(|it| it["contents"][0]["text"].as_str());
    texts.map(Option::unwrap).collect()
}

fn two_turns() -> ActingAgent {
    turns(vec![
        vec![Message::assistant("one")],
        vec![Message::assistant("two")],
    ])
}

/// The input is a part of the request here, so only the read of the history can wait. The order is the same as in Python.
#[tokio::test]
async fn test_reads_overlap_and_preserve_order() {
    let agent = two_turns();
    let (host, _) = kept(agent.clone(), HistorySource::Host);
    let caller = Caller::local(host);
    let first = caller.say("first", false).await;
    caller.follow("second", false, &first).await.complete();
    assert_eq!(texts(&input_of(&agent, 1)), ["first", "one", "second"]);
}

#[tokio::test]
async fn test_history_read_skipped_without_agent_server_history() {
    let client = recording();
    let agent = chat(&client).provider(History::new(SessionHistory::new()));
    let (host, _) = kept(agent.build().unwrap(), HistorySource::Agent);
    let store = Faulty::changes_items(answers(), |_| panic!("nobody needs the items"));
    let caller = Caller::local(host.responses(Arc::new(store)));
    let first = caller.say("first", false).await;
    caller.follow("second", false, &first).await.complete();
    assert_eq!(heard(&client)[1], ["first", "recorded", "second"]);
}

#[tokio::test]
async fn test_failed_read_cancels_and_drains_sibling() {
    let agent = two_turns();
    let (host, _) = kept(agent.clone(), HistorySource::Host);
    let error = StoreError::new(StoreErrorKind::Unavailable, "private store text");
    let store = Faulty::fails_history(answers(), error);
    let caller = Caller::local(host.responses(Arc::new(store)));
    let first = caller.say("first", false).await;
    let second = caller.follow("second", false, &first).await;
    assert!(!second.body.contains("private store text"));
    assert_eq!(agent.requests().len(), 1);
}

#[tokio::test]
async fn test_session_preparation_failure_cancels_pending_reads() {
    let agent = agent(stream(vec![vec![text("one")]]));
    let (host, sessions) = kept(agent.clone(), HistorySource::Host);
    let caller = Caller::local(host);
    let first = caller.say("first", false).await;
    sessions.fail_load(Error::new(ErrorKind::Storage, "session prep boom"));
    let second = caller.follow("second", true, &first).await;
    assert_eq!(second.answer()["status"], "failed");
    assert!(!second.body.contains("boom"));
    assert_eq!(agent.requests().len(), 1);
    assert_eq!(agent.open_runs(), 0);
}

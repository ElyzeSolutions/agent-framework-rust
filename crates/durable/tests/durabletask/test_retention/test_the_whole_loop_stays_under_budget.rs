//! Many turns with a small budget.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::ChatRequest;
use agent_framework_core::types::{Message, Role};
use agent_framework_durable::{Retention, RetentionMode, StateBudget};
use agent_framework_testkit::{FakeClient, ManualClock, Reply, say};
use serde_json::{Value, json};

use super::BUDGET;
use crate::host::{Host, chat};
use crate::retention::ids;

const LIMIT: u64 = 60_000;
const TURNS: usize = 20;
const WINDOW: Duration = Duration::from_mins(1);

fn reply(request: &ChatRequest) -> agent_framework_core::types::ChatResponse {
    let users = request
        .messages
        .visible()
        .filter(|one| one.role == Role::USER);
    let asked = users.last().map_or_default(Message::text);
    say(format!("answering:{asked} {}", "x".repeat(4_000)))
}

async fn drive(mode: RetentionMode, budget: StateBudget) -> (Host, Vec<String>) {
    let client = FakeClient::new((0..TURNS).map(|_| Reply::decide(reply)));
    let clock = ManualClock::new();
    let rules = Retention::new().with_mode(mode).with_budget(budget);
    let agent = chat(&client)
        .with_retention(rules)
        .with_delivery_window(WINDOW)
        .with_clock(Arc::new(clock.clone()));
    let mut host = Host::new(agent);
    let mut replies = Vec::new();
    for turn in 0..TURNS {
        let id = format!("corr-{turn}");
        let answer = host.say(&format!("question {turn}"), &id).await;
        let state = host.state();
        let saved = state.result(&id).unwrap().unwrap().response().unwrap();
        assert_eq!(json!(saved), json!(answer));
        replies.push(saved.text());
        let data = host.raw()["data"].clone();
        let results = data["terminalResults"].as_object().unwrap();
        assert_eq!(results.keys().collect::<Vec<_>>(), [&id]);
        let receipts = data["completionReceipts"].as_object().unwrap();
        assert_eq!(receipts.len(), turn + 1);
        if let StateBudget::Bytes(budget) = budget {
            assert!(size(&host) * 100 < budget * 85);
        }
        clock.advance(WINDOW + Duration::from_secs(1));
    }
    (host, replies)
}

fn size(host: &Host) -> u64 {
    host.saved.as_ref().unwrap().len() as u64
}

#[tokio::test]
async fn test_keep_all_with_a_budget_stays_bounded_across_many_turns() {
    for budget in [BUDGET, LIMIT] {
        let (host, _) = drive(RetentionMode::KeepAll, StateBudget::Bytes(budget)).await;
        assert!(size(&host) <= budget);
    }
}

#[tokio::test]
async fn test_follow_compaction_falls_back_to_pressure_eviction() {
    let budget = StateBudget::Bytes(LIMIT);
    let (host, _) = drive(RetentionMode::FollowCompaction, budget).await;
    assert!(size(&host) <= LIMIT);
    assert!((2..TURNS * 2).contains(&ids(&host.state()).len()));
}

#[tokio::test]
async fn test_every_turn_still_gets_its_own_answer() {
    let (_, replies) = drive(RetentionMode::KeepAll, StateBudget::Bytes(LIMIT)).await;
    for (turn, reply) in replies.iter().enumerate() {
        let start = format!("answering:question {turn} x");
        assert!(reply.starts_with(&start));
    }
}

#[tokio::test]
async fn test_history_is_actually_trimmed_not_just_small() {
    let (host, _) = drive(RetentionMode::KeepAll, StateBudget::Bytes(LIMIT)).await;
    let kept = ids(&host.state()).len();
    assert!((2..TURNS * 2).contains(&kept));
    let gone = &host.raw()["data"]["truncation"]["evictedMessageCount"];
    assert_eq!(*gone, TURNS * 2 - kept);
}

#[tokio::test]
async fn test_keep_all_without_a_budget_lets_it_grow_past_the_limit() {
    let (host, _) = drive(RetentionMode::KeepAll, StateBudget::Off).await;
    assert!(size(&host) > LIMIT);
    assert_eq!(ids(&host.state()).len(), TURNS * 2);
    assert_eq!(host.raw()["data"].get("truncation"), None::<&Value>);
}

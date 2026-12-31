//! Names on one worker, and the limits that reach an entity.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_durable::{
    DurableAgent, HistoryMode, Retention, RetentionMode, StateBudget, Tasks, TurnListener,
};
use agent_framework_testkit::{FakeClient, say};
use agent_framework_workflows::Workflow;
use serde_json::Value;

use crate::bench::{pass, single};
use crate::host::{Host, Plain, chat};
use crate::registered::{self, configure, configure_with, node, outer, runs, steps, workflow};
use crate::retention::{old, turns};

const LIMIT: u64 = 20_000;

/// The size of the state after a turn. Before it, the conversation has about 27,000 bytes.
async fn size_after_turn(agent: DurableAgent) -> usize {
    let mut seed = agent_framework_durable::SessionState::new();
    turns(&mut seed, 12, 1_000, |_| old());
    let mut host = Host::new(agent).with_state(&Value::Object(seed.into_json()));
    host.say("question", "new").await;
    host.saved.unwrap().len()
}

fn agent() -> DurableAgent {
    chat(&FakeClient::new([say("answer")]))
}

#[test]
fn test_case_folded_agent_identity_is_checked_before_native_registration() {
    let mut tasks = Tasks::new();
    let named = |name: &str| Plain::say("x").named(name).durable();
    named("Assistant").register(&mut tasks).unwrap();
    named("assistant").register(&mut tasks).unwrap_err();
    // The scheduler has the names of entities in small letters.
    assert_eq!(tasks.names().entities, ["dafx-assistant"]);
}

#[tokio::test]
async fn test_dts_worker_resolves_backend_budget_on_every_surface() {
    let size = size_after_turn(agent().with_state_limit(LIMIT)).await;
    assert!(size < 20_000, "{size}");
}

#[tokio::test]
async fn test_explicit_budget_works_with_an_unknown_backend() {
    let rules = Retention::new().with_budget(StateBudget::Bytes(LIMIT));
    let agent = agent().with_state_limit(u64::MAX).with_retention(rules);
    let size = size_after_turn(agent).await;
    assert!(size < 20_000, "{size}");
}

/// `alpha-beta` with `gamma` and `alpha` with `beta-gamma` give the same name.
#[test]
fn test_ambiguous_concatenations_fail_before_backend_or_metadata_changes() {
    let step = |name: &str, id: &str| single(name, &pass(id));
    let pairs: [[Workflow; 2]; 2] = [
        [step("alpha-beta", "gamma"), step("alpha", "beta-gamma")],
        [
            workflow("alpha-beta", "gamma"),
            workflow("alpha", "beta-gamma"),
        ],
    ];
    for [left, right] in pairs {
        let mut tasks = Tasks::new();
        let both = outer("root", &[("a", left.clone()), ("b", right.clone())]);
        let error = configure(&mut tasks, &both).unwrap_err();
        assert!(error.contains("dafx-alpha-beta-gamma"), "{error}");
        assert_eq!(tasks.names(), Tasks::new().names());

        configure(&mut tasks, &left).unwrap();
        let before = tasks.names();
        let error = configure(&mut tasks, &right).unwrap_err();
        assert!(error.contains("dafx-alpha-beta-gamma"), "{error}");
        assert_eq!(tasks.names(), before);
        configure(&mut tasks, &workflow("corrected", "node")).unwrap();
    }
}

#[test]
fn test_standalone_and_workflow_owners_cannot_share_an_entity() {
    let shared = registered::agent("alpha-beta-node");
    let inside = agent_framework_workflows::AgentExecutor::new(Arc::clone(&shared)).id("node");
    let same = single("alpha-beta", &inside.build().unwrap());
    for workflow in [same, workflow("alpha-beta", "node")] {
        for is_standalone_first in [false, true] {
            let mut tasks = Tasks::new();
            let standalone = DurableAgent::new(Arc::clone(&shared)).unwrap();
            if is_standalone_first {
                standalone.register(&mut tasks).unwrap();
            } else {
                configure(&mut tasks, &workflow).unwrap();
            }
            let before = tasks.names();
            if is_standalone_first {
                let error = configure(&mut tasks, &workflow).unwrap_err();
                assert!(error.contains("dafx-alpha-beta-node"), "{error}");
            } else {
                let standalone = DurableAgent::new(Arc::clone(&shared)).unwrap();
                standalone.register(&mut tasks).unwrap_err();
            }
            assert_eq!(tasks.names(), before);
        }
    }
}

#[test]
fn test_native_registry_allows_the_same_name_for_different_artifact_kinds() {
    let workflows = [
        workflow("alpha-beta", "gamma"),
        single("alpha", &pass("beta-gamma")),
        single("alpha-beta-gamma", &pass("node")),
    ];
    let name = "dafx-alpha-beta-gamma".to_owned();
    for is_nested in [false, true] {
        for is_reversed in [false, true] {
            let mut tasks = Tasks::new();
            let mut workflows = workflows.clone();
            if is_reversed {
                workflows.reverse();
            }
            if is_nested {
                let [a, b, c] = workflows;
                let root = outer("root", &[("a", a), ("b", b), ("c", c)]);
                configure(&mut tasks, &root).unwrap();
            } else {
                for workflow in &workflows {
                    configure(&mut tasks, workflow).unwrap();
                }
            }
            assert!(tasks.names().entities.contains(&name));
            assert!(steps(&tasks).contains(&name) && runs(&tasks).contains(&name));
        }
    }
}

struct Listener;

impl TurnListener for Listener {}

type Change = fn(DurableAgent) -> DurableAgent;

#[test]
fn test_shared_workflow_reuse_requires_identical_resolved_settings() {
    let retention = Retention::new().with_budget(StateBudget::BackendLimit);
    assert_eq!(retention.mode, RetentionMode::KeepAll);
    let changes: [Change; 10] = [
        |agent| agent.with_retention(Retention::new()),
        |agent| {
            let mode = RetentionMode::FollowCompaction;
            let rules = Retention::new().with_budget(StateBudget::BackendLimit);
            agent.with_retention(rules.with_mode(mode))
        },
        |agent| {
            let rules = Retention::new().with_budget(StateBudget::BackendLimit);
            agent.with_retention(rules.with_watermarks(0.99, 0.1))
        },
        |agent| agent.with_state_limit(8_192),
        |agent| agent.with_delivery_window(Duration::from_secs(17)),
        |agent| agent.with_time_to_live(Duration::from_secs(17)),
        |agent| agent.with_check_pause(Duration::from_secs(17)),
        |agent| agent.with_history(HistoryMode::Replay),
        |agent| agent.with_listener(Arc::new(Listener)),
        |agent| agent.with_old_sessions(),
    ];
    for (number, change) in changes.into_iter().enumerate() {
        let mut tasks = Tasks::new();
        let child = workflow("shared", "node");
        let (first, second) = ("first", "second");
        configure(&mut tasks, &outer(first, &[("sub", child.clone())])).unwrap();
        let before = tasks.names();
        let second = outer(second, &[("sub", child)]);
        let error = configure_with(&mut tasks, &second, change).unwrap_err();
        // Old sessions need the second generation of names, so this one fails before.
        let expected = if number == 9 {
            "Old sessions"
        } else {
            "other settings"
        };
        assert!(error.contains(expected), "{number}: {error}");
        assert_eq!(tasks.names(), before);
        configure(&mut tasks, &second).unwrap();
        assert_eq!(tasks.names().entities, ["dafx-shared-node"]);
    }
}

#[test]
fn test_repeated_identical_workflow_is_benign_and_names_are_unchanged() {
    let mut tasks = Tasks::new();
    let workflow = single("Orders", &node("review", "assistant"));
    for _ in 0..2 {
        configure(&mut tasks, &workflow).unwrap();
        assert_eq!(tasks.names().entities, ["dafx-orders-review"]);
        assert_eq!(runs(&tasks), ["dafx-Orders"]);
        assert_eq!(steps(&tasks).len(), 0);
    }
}

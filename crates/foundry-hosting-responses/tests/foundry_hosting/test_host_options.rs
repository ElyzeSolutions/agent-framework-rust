//! The settings of the hosts, and the turns of one conversation.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Message;
use agent_framework_foundry_hosting::{FoundryServer, StoreError, StoreErrorKind};
use agent_framework_foundry_hosting_responses::{BackgroundSource, HistorySource, ResponsesHost};
use agent_framework_testkit::Act;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::support::gated::{Gated, assert_locked};
use crate::support::sessions::{Sessions, until};
use crate::support::stores::Faulty;
use crate::support::{Caller, answers, host, input_of, local, says};

/// The text when another server has the turn.
const CLAIMED: &str = "This workflow has an in-flight turn. Wait for it or start a fresh lineage.";

fn talk(id: &str) -> Value {
    json!({"conversation": id})
}

#[tokio::test]
async fn test_history_limit_inherits_sdk_default_or_sets_an_explicit_cap() {
    for (limit, expected) in [(None, 5), (Some(3), 4)] {
        let agent = says("answer");
        let mut host = host(&agent).sessions(Arc::new(Sessions::default()));
        if let Some(limit) = limit {
            host = host.most_history_items(limit);
        }
        let caller = Caller::local(host);
        let first = caller.say("one", false).await;
        let second = caller.follow("two", false, &first).await;
        caller.follow("three", false, &second).await.complete();
        assert_eq!(input_of(&agent, 2).len(), expected);
        assert_eq!(
            agent.requests()[2].input.last(),
            Some(&Message::user("three"))
        );
    }
}

/// The caller of a silent run gets comments, and a server that ends waits only the given time.
#[tokio::test(start_paused = true)]
async fn test_response_operational_settings_reach_the_sdk() {
    let agent = crate::support::agent(Act::Wait(vec![]));
    let host = host(&agent)
        .history(HistorySource::Agent)
        .sessions(Arc::new(Sessions::default()))
        .keep_alive(Duration::from_secs(3))
        .shutdown_grace(Duration::from_secs(2));
    let (router, end) = FoundryServer::from(local())
        .with(host)
        .unwrap()
        .into_parts();
    let caller = Caller::of_router(router);
    let start = tokio::time::Instant::now();
    let (reply, ()) = tokio::join!(caller.say("hello", true), async {
        until(|| agent.open_runs() == 1).await;
        tokio::time::sleep(Duration::from_secs(10)).await;
        end.await;
    });
    assert_eq!(reply.answer()["status"], "failed");
    assert!(
        reply.body.matches(": still here").count() >= 3,
        "{}",
        reply.body
    );
    let time = start.elapsed();
    assert!(
        time >= Duration::from_secs(12) && time < Duration::from_secs(15),
        "{time:?}"
    );
}

#[test]
fn test_agent_setting_applicability_fails_before_sdk_construction() {
    type Change = fn(ResponsesHost) -> ResponsesHost;
    let cases: [(Change, &str); 4] = [
        (|host| host.most_history_items(0), "max_history_items"),
        (
            |host| host.most_history_items(3).history(HistorySource::Agent),
            "max_history_items",
        ),
        (
            |host| {
                host.most_history_items(3)
                    .history(HistorySource::InferenceService)
            },
            "max_history_items",
        ),
        (ResponsesHost::recover_background, "background_recovery"),
    ];
    for (change, name) in cases {
        let refused = FoundryServer::from(local()).with(change(host(&says("hi"))));
        let error = refused.unwrap_err();
        assert!(error.message().contains(name), "{error}");
    }
    let good = host(&says("hi"))
        .history(HistorySource::Agent)
        .background(BackgroundSource::Host);
    assert!(FoundryServer::from(local()).with(good).is_ok());
}

#[tokio::test]
async fn test_responses_requests_that_name_no_conversation_are_not_checked() {
    for gated in Gated::both() {
        let both = async {
            gated.started(1).await;
            gated.post("second", json!({})).await.complete();
            assert_eq!(gated.runs.all(), ["first", "second"]);
            gated.open();
        };
        let (first, ()) = tokio::join!(gated.post("first", json!({})), both);
        first.complete();
    }
}

#[tokio::test]
async fn test_two_requests_from_one_previous_response_are_a_legal_fork_on_the_agent_host() {
    let gated = Gated::agent();
    let parent = gated.post("parent", json!({})).await;
    let more = || json!({"previous_response_id": parent.id()});
    let other = async {
        gated.started(2).await;
        gated.post("second", more()).await.complete();
        assert_eq!(gated.runs.all(), ["parent", "first", "second"]);
        gated.open();
    };
    let (first, ()) = tokio::join!(gated.post("first", more()), other);
    first.complete();
}

/// Two requests at the same moment, and a second server that cannot know the turn of the first one.
#[tokio::test]
async fn test_request_that_passed_the_route_check_while_busy_fails_before_it_runs() {
    for stream in [false, true] {
        let more = || json!({"conversation": "conv_race", "stream": stream});
        let gated = Gated::agent();
        let other = async {
            let second = gated.post("second", more()).await;
            assert_locked(&second);
            gated.started(1).await;
            gated.open();
        };
        let (first, ()) = tokio::join!(gated.post("first", talk("conv_race")), other);
        first.complete();
        assert_eq!(gated.runs.all(), ["first"]);

        let (flows, runs, gate) = Gated::flows();
        let one = Gated::of(flows.host(), runs.clone(), Arc::clone(&gate));
        let two = Gated::of(flows.host(), runs.clone(), gate);
        let other = async {
            one.started(1).await;
            let second = two.post("second", more()).await;
            assert_eq!(second.status, 200);
            second.assert_failure("conversation_locked", CLAIMED);
            one.open();
        };
        let (first, ()) = tokio::join!(one.post("first", talk("conv_race")), other);
        first.complete();
        assert_eq!(runs.all(), ["first"]);
    }
}

#[tokio::test]
async fn test_responses_agent_reserves_named_conversation_before_sdk_history_prefetch() {
    let gate = Arc::new(Semaphore::new(0));
    let store = Arc::new(Faulty::waits_for_history(answers(), Arc::clone(&gate)));
    let gated = Gated::agent_with(Arc::clone(&store) as _);
    let other = async {
        until(|| store.histories() == 1).await;
        assert_locked(&gated.post("second", talk("conv_prefetch_race")).await);
        assert_eq!(store.histories(), 1);
        assert_eq!(gated.runs.len(), 0);
        gate.add_permits(1);
        gated.started(1).await;
        gated.open();
    };
    let first = gated.post("first", talk("conv_prefetch_race"));
    let (first, ()) = tokio::join!(first, other);
    first.complete();
}

#[tokio::test]
async fn test_responses_agent_releases_unclaimed_reservation_after_sdk_prefetch_failure() {
    let error = StoreError::new(StoreErrorKind::Unavailable, "history unavailable");
    let store = Arc::new(Faulty::fails_history(answers(), error));
    let gated = Gated::agent_with(Arc::clone(&store) as _);
    let failed = gated.post("first", talk("conv_prefetch_failure")).await;
    assert_eq!(failed.status, 500);
    store.heal();
    let second = gated.post("second", talk("conv_prefetch_failure")).await;
    second.complete();
    assert_eq!(gated.runs.all(), ["second"]);
}

/// The conversation is free as soon as the answer is saved, and the caller reads the end only after that.
#[tokio::test]
async fn test_responses_agent_keeps_reservation_until_sdk_finishes_sending_response() {
    let gate = Arc::new(Semaphore::new(0));
    let store = Arc::new(Faulty::waits_to_update(answers(), Arc::clone(&gate)));
    let gated = Gated::agent_with(Arc::clone(&store) as _);
    let other = async {
        until(|| store.updates() == 1).await;
        assert_locked(&gated.post("second", talk("conv_send")).await);
        gate.add_permits(100);
    };
    let (first, ()) = tokio::join!(gated.post("one", talk("conv_send")), other);
    first.complete();
    gated.post("second", talk("conv_send")).await.complete();
    assert_eq!(gated.runs.all(), ["one", "second"]);
}

#[tokio::test]
async fn test_responses_agent_background_turn_owns_reservation_until_turn_finishes() {
    let gated = Gated::agent();
    let more = json!({"conversation": "conv_background", "background": true});
    let created = gated.post("first", more).await;
    assert_eq!(created.status, 200);
    gated.started(1).await;
    assert_locked(&gated.post("second", talk("conv_background")).await);
    assert_eq!(gated.runs.all(), ["first"]);
    gated.open();
    gated.caller.until_done(&created.id()).await;
    gated
        .post("second", talk("conv_background"))
        .await
        .complete();
}

#[tokio::test(start_paused = true)]
async fn test_recovered_workflow_response_is_not_rejected_for_a_busy_conversation() {
    let (flows, runs, gate) = Gated::flows();
    let flows = flows.with(|host| host.recover_background().shutdown_grace(Duration::ZERO));
    let (caller, life) = flows.life();
    let more = json!({"conversation": "conv_recovered", "background": true});
    let id = caller.send("first", more).await.id();
    until(|| runs.len() == 1).await;
    life.end().await;
    // The next server gets a new turn for the conversation while it goes on with the lost answer.
    let (caller, _life) = flows.life();
    let next = Gated::of(flows.host(), runs, gate);
    let next = Gated {
        caller: caller.0,
        ..next
    };
    // The lost step runs again, and the lost server can have taken a permit.
    next.gate.add_permits(100);
    let new = next.post("second", talk("conv_recovered"));
    let (answer, new) = tokio::join!(next.caller.until_done(&id), new);
    assert_eq!(answer["status"], "completed", "{answer}");
    assert!(matches!(new.status.as_u16(), 200 | 400));
}

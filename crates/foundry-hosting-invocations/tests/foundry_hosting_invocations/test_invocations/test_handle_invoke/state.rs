//! The state between two turns.

use std::sync::Arc;

use agent_framework_foundry_hosting::{AgentSource, MemoryStateStores};
use agent_framework_foundry_hosting_invocations::InvocationsHost;
use agent_framework_testkit::{ActingAgent, in_time};
use serde_json::json;

use super::super::host;
use super::super::slow::Slow;
use super::session;
use crate::support::sessions::Sessions;
use crate::support::{Caller, delta, hosted, until};

#[tokio::test]
async fn test_overlapping_hosted_invocations_do_not_overwrite_state() {
    for (is_stream, is_stored) in [(false, false), (false, true), (true, false), (true, true)] {
        let state = MemoryStateStores::new();
        let caller = |agent: &Slow| {
            let host = InvocationsHost::new(AgentSource::new(agent.clone()).unwrap());
            Caller::hosted(host.state(Arc::new(state.clone())))
        };
        let seen = u64::from(is_stored);
        if is_stored {
            caller(&Slow::new("wait")).say("seed", false).await.text();
        }
        // Two containers get a request for the same session.
        let agents = [Slow::new("next"), Slow::new("next")];
        let [first, second] = agents.each_ref().map(|agent| {
            let caller = caller(agent);
            tokio::spawn(async move { caller.say("next", is_stream).await })
        });
        until(|| agents.iter().all(|agent| agent.started() == 1)).await;
        agents[0].go_on();
        let first = in_time(first).await.unwrap();
        assert_eq!(first.text(), (seen + 1).to_string());
        agents[1].go_on();
        let second = in_time(second).await.unwrap();
        second.assert_conflict();
        if is_stream {
            assert_eq!(second.events().len(), 2);
            assert_eq!(second.events()[0], delta(&(seen + 1).to_string()));
        }
        // Only the first turn is there.
        let next = caller(&Slow::new("wait")).say("verify", false).await;
        assert_eq!(next.text(), (seen + 2).to_string());
    }
}

/// No session stays in the memory of the host. A turn gets it from the store.
#[tokio::test]
async fn test_completed_sessions_are_released_and_state_is_restored() {
    let (agent, sessions) = (ActingAgent::saying("ok"), Sessions::default());
    let caller = Caller::local(host(&agent, &sessions));
    let ids = ["first", "second", "third", "first"];
    for id in ids {
        caller.with_session(id).say("hello", false).await.text();
    }
    assert_eq!(sessions.loads(), ids);
    let runs = |run| session(&agent, run).get::<u64>("runs").unwrap();
    assert_eq!([0, 1, 2, 3].map(runs), [1, 1, 1, 2].map(Some));
}

#[tokio::test]
async fn test_session_state_is_restored_across_requests_and_hosts() {
    let (agent, sessions) = (ActingAgent::saying("ok"), Sessions::default());
    for text in ["one", "two"] {
        Caller::local(host(&agent, &sessions))
            .say(text, false)
            .await
            .text();
    }
    assert_eq!(session(&agent, 0).get("runs").unwrap(), Some(json!(1)));
    assert_eq!(session(&agent, 1).get("runs").unwrap(), Some(json!(2)));
}

#[tokio::test]
async fn test_hosted_sessions_preserve_identifier_boundaries() {
    let cases = [
        [("session:segment", "user"), ("session", "segment:user")],
        [("session,segment", "user"), ("session", "segment,user")],
        [("session", "first-user"), ("session", "second-user")],
        [("first-session", "user"), ("second-session", "user")],
    ];
    for is_stream in [false, true] {
        for people in cases {
            let (agent, sessions) = (ActingAgent::streaming(&["ok"]), Sessions::default());
            for run in 1..=2 {
                for (session, user) in people {
                    let caller = Caller::new(host(&agent, &sessions), hosted(session));
                    let caller = caller.without_session().as_user(user, "call-1");
                    assert_eq!(caller.say("Hi", is_stream).await.text(), "ok");
                    let last = super::session(&agent, agent.requests().len() - 1);
                    assert_eq!(last.get::<u64>("runs").unwrap(), Some(run));
                }
            }
            assert_ne!(session(&agent, 0).id(), session(&agent, 1).id());
        }
    }
}

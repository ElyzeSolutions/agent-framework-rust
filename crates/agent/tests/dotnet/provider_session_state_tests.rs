use agent_framework_agent::ChatAgent;
use agent_framework_core::{AgentExt as _, Session};
use agent_framework_testkit::FakeClient;
use serde::{Deserialize, Serialize};

use crate::support::{Probe, Seen, play};

#[derive(Default, Serialize, Deserialize)]
struct Count {
    runs: u32,
}

/// Counts the runs of a session under its own key, and writes the number down.
fn counter(id: &'static str, seen: &Seen) -> Probe {
    let copy = seen.clone();
    Probe::new(id, &Seen::default(), move |turn| {
        let count = turn.session.update(id, |count: &mut Count| {
            count.runs += 1;
            count.runs
        });
        copy.add(format!("{id} {}", count.unwrap()));
    })
}

#[tokio::test]
async fn get_or_initialize_state_isolates_state_between_different_keys() {
    let seen = Seen::default();
    let both = ChatAgent::builder(FakeClient::default())
        .provider(counter("one", &seen))
        .provider(counter("two", &seen));
    let one = ChatAgent::builder(FakeClient::default()).provider(counter("one", &seen));
    let session = Session::new();
    for agent in [one, both] {
        let agent = agent.build().unwrap();
        play(agent.run("Hi").session(&session), false)
            .await
            .unwrap();
    }
    assert_eq!(seen.take(), ["one 1", "one 2", "two 1"]);
}

#[tokio::test]
async fn get_or_initialize_state_isolates_state_between_different_sessions() {
    let seen = Seen::default();
    let agent = ChatAgent::builder(FakeClient::default()).provider(counter("one", &seen));
    let agent = agent.build().unwrap();
    let (first, second) = (Session::new(), Session::new());
    for session in [&first, &first, &second] {
        play(agent.run("Hi").session(session), false).await.unwrap();
    }
    assert_eq!(seen.take(), ["one 1", "one 2", "one 1"]);
}

#[tokio::test]
async fn get_or_initialize_state_re_initializes_when_session_is_null() {
    let seen = Seen::default();
    let agent = ChatAgent::builder(FakeClient::default()).provider(counter("one", &seen));
    let agent = agent.build().unwrap();
    for _ in 0..2 {
        play(agent.run("Hi"), false).await.unwrap();
    }
    assert_eq!(seen.take(), ["one 1", "one 1"]);
}

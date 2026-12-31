//! The client of a screen sends its own state for the session.

use agent_framework_ag_ui::{AgUiAgent, RequestFacts, RunInput};
use agent_framework_core::Agent;
use agent_framework_telemetry::LoggedAgent;
use agent_framework_testkit::{FakeClient, in_time, say};
use futures_util::StreamExt as _;
use serde_json::json;

use super::Talk;

/// A state that nobody can read stops a run. So the run ends well only when the state of the client did not get to the labels.
async fn check(client: &FakeClient, agent: impl Agent + 'static) {
    let input = json!({
        "messages": [{"role": "user", "content": "hello"}],
        "state": {"secure_agent": "from the client"},
    });
    let input: RunInput = serde_json::from_value(input).unwrap();
    let events = AgUiAgent::new(agent).run(input, RequestFacts::new());
    let events: Vec<_> = in_time(events.collect()).await;
    for event in events {
        event.unwrap();
    }
    assert_eq!(client.calls(), 1);
}

#[tokio::test]
async fn the_client_of_a_screen_cannot_write_the_labels() {
    let talk = Talk::new(FakeClient::new([say("hi")]));
    check(&talk.client, talk.agent.build().unwrap()).await;
}

#[tokio::test]
async fn the_client_of_a_screen_cannot_write_the_labels_of_an_agent_in_another_one() {
    let talk = Talk::new(FakeClient::new([say("hi")]));
    let agent = LoggedAgent::new(talk.agent.build().unwrap());
    check(&talk.client, agent).await;
}

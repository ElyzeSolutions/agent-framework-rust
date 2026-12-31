//! An agent that a program makes of a client.

use agent_framework_agent::ChatAgent;
use agent_framework_compaction::TruncationStrategy;
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt as _, Compaction};
use agent_framework_testkit::{FakeClient, Play, in_time, options};
use serde_json::json;

use crate::support::{assistant, map};

#[test]
fn test_base_client_as_agent_uses_explicit_additional_properties() {
    let agent = ChatAgent::builder(FakeClient::default()).property("team", "core");
    let agent = agent.build().unwrap();
    assert_eq!(*agent.additional_properties(), map(json!({"team": "core"})));
}

/// In Python the client itself has compaction. Here the settings are of the one that runs, so two that share a client share nothing
/// else.
#[tokio::test]
async fn test_base_client_as_agent_does_not_copy_client_compaction_defaults() {
    let input = || vec![Message::user("Hello"), assistant("Previous response")];
    let client = FakeClient::default();
    let play = Play::new(&client, options(&[])).messages(input());
    let play = play.config(|config| {
        config.compaction = Compaction::new(TruncationStrategy::new(1, 1).unwrap());
    });
    play.whole().await.unwrap();
    let agent = ChatAgent::builder(client.clone()).name("shared-client-agent");
    let agent = agent.build().unwrap();
    in_time(agent.run(input())).await.unwrap();
    let requests = client.requests();
    let sizes = requests
        .iter()
        .map(|request| request.messages.visible().count());
    assert_eq!(sizes.collect::<Vec<_>>(), [1, 2]);
}

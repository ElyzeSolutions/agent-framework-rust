//! The id of a history that counts for one run.

use agent_framework_agent::RunHistory;
use agent_framework_core::types::ErrorKind;

use super::*;
use crate::support::{Probe, Seen, Shelf};

fn shelf(id: &'static str) -> Shelf {
    Shelf {
        id,
        old: Vec::new(),
        seen: Seen::default(),
    }
}

#[tokio::test]
async fn run_async_throws_when_override_chat_history_provider_state_key_clashes_with_ai_context_provider_async()
 {
    let client = FakeClient::new([say("response")]);
    let provider = Probe::quiet("SharedKey", &Seen::default());
    let agent = ChatAgent::builder(client.clone()).provider(provider);
    let (agent, session) = (agent.build().unwrap(), Session::new());
    let run = agent.run("test").session(&session);
    let run = run.value(RunHistory::new(shelf("SharedKey")));
    let error = play(run, false).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("'SharedKey'"));
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn run_async_succeeds_when_override_chat_history_provider_shares_key_with_default_async() {
    let client = FakeClient::new([say("response")]);
    let agent = ChatAgent::builder(client).provider(History::new(shelf("SameKey")));
    let (agent, session) = (agent.build().unwrap(), Session::new());
    let run = agent.run("test").session(&session);
    let run = run.value(RunHistory::new(shelf("SameKey")));
    assert_eq!(play(run, false).await.unwrap().text(), "response");
}

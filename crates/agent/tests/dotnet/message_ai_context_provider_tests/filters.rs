//! What a provider sees of the messages of others.

use agent_framework_agent::{ChatAgent, FilteredProvider, SessionHistory};
use agent_framework_core::{AgentExt as _, History, Session};
use agent_framework_testkit::{FakeClient, in_time, say};

use crate::noted::{Fact, Noted, Notes, everything};

/// The input that a provider sees behind a history and another provider.
async fn seen(filter: impl FnOnce(FilteredProvider) -> FilteredProvider) -> Vec<String> {
    let notes = Notes::default();
    let provider = filter(FilteredProvider::new(Noted(notes.clone())).unwrap());
    let agent = ChatAgent::builder(FakeClient::new([say("Answer"), say("Second")]))
        .provider(History::new(SessionHistory::new()))
        .provider(Fact("ContextProvider"))
        .provider(provider);
    let agent = agent.build().unwrap();
    let session = Session::new();
    for input in ["History", "External"] {
        in_time(agent.run(input).session(&session)).await.unwrap();
    }
    notes.seen().before
}

#[tokio::test]
async fn invoking_async_filters_input_to_external_only_by_default_async() {
    assert_eq!(seen(|provider| provider).await, ["External"]);
}

#[tokio::test]
async fn invoking_async_uses_custom_provide_input_filter_async() {
    let all = seen(|provider| provider.input(everything)).await;
    assert_eq!(all, ["History", "Answer", "ContextProvider", "External"]);
}

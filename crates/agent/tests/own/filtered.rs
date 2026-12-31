//! Filters around a provider and in a history.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::{ChatAgent, FilteredProvider, SessionHistory};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{ErrorKind, Message, Result};
use agent_framework_core::{
    AgentExt as _, ContextProvider, History, HistoryStore as _, MessageFilter, Session, Turn,
};
use agent_framework_testkit::{FakeClient, in_time, say};

#[test]
fn a_history_is_refused_because_it_has_filters_of_its_own() {
    let Err(error) = FilteredProvider::new(History::new(SessionHistory::new())) else {
        panic!("it was accepted");
    };
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("in_memory"), "{error}");
}

/// Counts the looks at the complete list, and works once for each turn.
struct Looks(Arc<AtomicUsize>);

impl ContextProvider for Looks {
    fn id(&self) -> &'static str {
        "looks"
    }

    fn context_ready(&self, _: &mut Turn, messages: &MessageList) -> Result<()> {
        self.0.fetch_add(messages.entries().len(), Ordering::SeqCst);
        Ok(())
    }

    fn once_per_turn(&self) -> bool {
        true
    }
}

#[tokio::test]
async fn everything_else_of_the_provider_stays() {
    let looks = Arc::new(AtomicUsize::new(0));
    let provider = FilteredProvider::new(Looks(Arc::clone(&looks))).unwrap();
    let provider = provider.input(|_| Vec::new());
    assert_eq!(provider.id(), "looks");
    assert!(provider.once_per_turn());
    let client = FakeClient::new([say("answer")]);
    let agent = ChatAgent::builder(client).provider(provider);
    in_time(agent.build().unwrap().run("Hello")).await.unwrap();
    // The list for the model has the input, whatever the filter says.
    assert_eq!(looks.load(Ordering::SeqCst), 1);
}

/// A filter that takes out everything saves nothing, and the next run still works.
#[tokio::test]
async fn a_history_that_keeps_nothing_is_empty() {
    let nothing = MessageFilter::new(|_| Vec::new());
    let client = FakeClient::new([say("one"), say("two")]);
    let agent = ChatAgent::builder(client.clone()).provider(History {
        filter_input: Some(nothing.clone()),
        filter_answers: Some(nothing),
        ..History::new(SessionHistory::new())
    });
    let agent = agent.build().unwrap();
    let session = Session::new();
    for input in ["first", "second"] {
        in_time(agent.run(input).session(&session)).await.unwrap();
    }
    assert_eq!(SessionHistory::new().load(&session).await.unwrap(), []);
    let requests = client.requests();
    let sent = requests[1].messages.visible().map(Message::text);
    assert_eq!(sent.collect::<Vec<_>>(), ["second"]);
}

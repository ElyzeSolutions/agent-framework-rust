//! The history that an agent keeps in the session when nobody else keeps one.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, ChatAgentBuilder, SessionHistory};
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{
    AgentExt, BoxFuture, ChatOptions, ClientInfo, ContextProvider, History, Session, Turn, keys,
};
use agent_framework_testkit::{FakeClient, in_time};

/// A provider that is no history. It remembers the providers that came before it.
#[derive(Default)]
struct Other(Arc<Mutex<Vec<String>>>);

impl ContextProvider for Other {
    fn id(&self) -> &'static str {
        "other"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let earlier = turn.context().iter().map(|(id, _)| id.to_string());
        self.0.lock().unwrap().extend(earlier);
        turn.add_messages("other", [Message::user("from other")]);
        Box::pin(std::future::ready(Ok(())))
    }
}

fn builder(stores_by_default: bool) -> ChatAgentBuilder {
    ChatAgent::builder(FakeClient::default().with_info(ClientInfo {
        stores_by_default,
        ..ClientInfo::default()
    }))
}

fn store(store: bool) -> ChatOptions {
    ChatOptions {
        store: Some(store),
        ..ChatOptions::default()
    }
}

/// Runs two times. The answer says whether the session keeps the messages.
async fn keeps(agent: ChatAgentBuilder, options: ChatOptions) -> bool {
    let agent = agent.build().unwrap();
    let session = Session::new();
    for _ in 0..2 {
        let run = agent.run("Hello").session(&session);
        in_time(run.options(options.clone())).await.unwrap();
    }
    session.contains(keys::HISTORY)
}

#[tokio::test]
async fn test_stores_by_default_skips_inmemory_injection() {
    assert!(!keeps(builder(true), ChatOptions::default()).await);
}

#[tokio::test]
async fn test_stores_by_default_false_injects_inmemory() {
    assert!(keeps(builder(false), ChatOptions::default()).await);
}

#[tokio::test]
async fn test_stores_by_default_with_store_false_injects_inmemory() {
    assert!(keeps(builder(true), store(false)).await);
}

#[tokio::test]
async fn test_store_true_skips_inmemory_injection() {
    assert!(!keeps(builder(false), store(true)).await);
}

#[tokio::test]
async fn test_stores_by_default_with_store_false_in_default_options_injects_inmemory() {
    let agent = builder(true).options(&store(false));
    assert!(keeps(agent, ChatOptions::default()).await);
}

#[tokio::test]
async fn test_non_history_context_provider_still_injects_inmemory() {
    let agent = builder(false).provider(Other::default());
    assert!(keeps(agent, ChatOptions::default()).await);
}

#[tokio::test]
async fn test_existing_loading_history_provider_skips_inmemory_injection() {
    let existing = History::new(SessionHistory::with_id("custom"));
    let agent = builder(false).provider(existing).provider(Other::default());
    assert!(!keeps(agent, ChatOptions::default()).await);
}

#[tokio::test]
async fn test_persist_only_history_provider_still_injects_inmemory() {
    let mut audit = History::new(SessionHistory::with_id("audit"));
    audit.load = false;
    let agent = builder(false).provider(audit);
    assert!(keeps(agent, ChatOptions::default()).await);
}

/// The part of Python about its security provider: the history comes before each provider of the program, and the program's last
/// provider stays the last one.
#[tokio::test]
async fn test_auto_inmemory_precedes_custom_security_labeler() {
    let last = Other::default();
    let seen = Arc::clone(&last.0);
    let agent = builder(false).provider(last);
    assert!(keeps(agent, ChatOptions::default()).await);
    assert_eq!(*seen.lock().unwrap(), [keys::HISTORY; 2]);
}

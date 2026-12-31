//! An agent runs once, also when it gives its answer in one piece or fails.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorKind, Result,
};
use agent_framework_durable::{TurnInfo, TurnListener};
use serde_json::json;

use crate::history::answer;
use crate::host::{Host, Plain};

#[derive(Clone, Default)]
struct Heard(Arc<Mutex<Vec<String>>>);

impl TurnListener for Heard {
    fn update<'a>(
        &'a self,
        update: &'a AgentResponseUpdate,
        _: &'a TurnInfo,
    ) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push(update.text());
        Box::pin(std::future::ready(Ok(())))
    }

    fn answer<'a>(
        &'a self,
        answer: &'a AgentResponse,
        _: &'a TurnInfo,
    ) -> BoxFuture<'a, Result<()>> {
        let text = format!("final {}", answer.text());
        self.0.lock().unwrap().push(text);
        Box::pin(std::future::ready(Ok(())))
    }
}

fn updates(texts: &[&str]) -> Vec<AgentResponseUpdate> {
    let updates = texts.iter().map(|text| AgentResponseUpdate {
        contents: vec![Content::text(*text)],
        ..AgentResponseUpdate::default()
    });
    updates.collect()
}

#[tokio::test]
async fn test_async_run_preserves_stream_selection_and_exact_callbacks() {
    for parts in [&["async ", "response"][..], &[]] {
        let agent = Plain::new([Ok(answer("async response"))]).streaming(updates(parts));
        let heard = Heard::default();
        let mut host = Host::new(agent.durable().with_listener(Arc::new(heard.clone())));
        assert_eq!(host.say("hello", "turn").await.text(), "async response");
        let wanted = [parts, &["final async response"]].concat();
        assert_eq!(*heard.0.lock().unwrap(), wanted);
        assert_eq!(agent.requests.lock().unwrap().len(), 1);
        let receipt = &host.raw()["data"]["completionReceipts"]["turn"];
        assert_eq!(receipt["outcome"], "succeeded");
    }
}

#[tokio::test]
async fn test_application_type_errors_are_terminal_not_capability_probes() {
    for parts in [&["partial"][..], &[]] {
        let error = Error::new(ErrorKind::Unsupported, "stream is not supported");
        let agent = Plain::new([Err(error)]).streaming(updates(parts));
        let heard = Heard::default();
        let mut host = Host::new(agent.durable().with_listener(Arc::new(heard.clone())));
        let failed = host.say("hello", "turn").await;
        assert!(failed.text().contains("stream is not supported"));
        assert_eq!(*heard.0.lock().unwrap(), parts);
        let again = host.say("hello", "turn").await;
        assert_eq!(json!(again), json!(failed));
        assert_eq!(agent.requests.lock().unwrap().len(), 1);
        let receipt = &host.raw()["data"]["completionReceipts"]["turn"];
        assert_eq!(receipt["outcome"], "failed");
    }
}

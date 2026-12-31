//! Opens and closes the client and the tool sources of an agent.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{
    AgentExt, BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, ToolSource,
};
use agent_framework_testkit::{FakeClient, in_time, say};

use super::sources::{Events, Server};

/// A client that says when it closes.
#[derive(Default)]
struct Client {
    inner: FakeClient,
    events: Events,
    fails: Arc<AtomicBool>,
}

impl ChatClient for Client {
    fn info(&self) -> &ClientInfo {
        self.inner.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        self.inner.respond(request)
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.events.lock().unwrap().push("client.exit".to_owned());
        let end = if self.fails.load(Ordering::SeqCst) {
            Err(Error::new(
                ErrorKind::ChatClient,
                "The client did not close.",
            ))
        } else {
            Ok(())
        };
        Box::pin(std::future::ready(end))
    }
}

fn client(events: &Events) -> Client {
    Client {
        events: Arc::clone(events),
        ..Client::default()
    }
}

fn agent(events: &Events, servers: &[Server]) -> ChatAgent {
    let mut builder = ChatAgent::builder(client(events));
    for server in servers {
        builder = builder.tool_source(server.clone());
    }
    builder.build().unwrap()
}

fn take(events: &Events) -> Vec<String> {
    std::mem::take(&mut events.lock().unwrap())
}

#[tokio::test]
async fn test_agent_explicit_open_close() {
    let events = Events::default();
    let agent = agent(&events, &[Server::new("mcp", &[]).logs_to(&events)]);
    agent.open().await.unwrap();
    assert_eq!(take(&events), ["mcp.enter"]);
    agent.close().await.unwrap();
    agent.close().await.unwrap();
    assert_eq!(take(&events), ["mcp.exit", "client.exit"]);
}

#[tokio::test]
async fn test_agent_manages_inherited_client_context() {
    for fails in [false, true] {
        let events = Events::default();
        let server = Server::new("mcp", &[]);
        server.fails.store(fails, Ordering::SeqCst);
        let agent = agent(&events, &[server]);
        let opened = agent.open().await;
        assert_eq!(opened.is_err(), fails);
        if !fails {
            assert!(events.lock().unwrap().is_empty());
            agent.close().await.unwrap();
        }
        agent.close().await.unwrap();
        assert_eq!(take(&events), ["client.exit"]);
    }
}

#[tokio::test]
async fn test_agent_still_accepts_client_without_lifecycle() {
    let agent = ChatAgent::builder(FakeClient::new([say("test response")]));
    let agent = agent.build().unwrap();
    agent.open().await.unwrap();
    let answer = in_time(agent.run("Hello")).await.unwrap();
    assert_eq!(answer.text(), "test response");
    agent.close().await.unwrap();
}

/// A program that fails between `open` and `close` still closes everything, and sees its own error.
#[tokio::test]
async fn test_agent_async_with_delegates_to_open_close() {
    let events = Events::default();
    let agent = agent(&events, &[Server::new("mcp", &[]).logs_to(&events)]);
    let work = async {
        agent.open().await?;
        assert_eq!(take(&events), ["mcp.enter"]);
        Err::<(), _>(Error::other("body failed"))
    };
    let end = work.await;
    agent.close().await.unwrap();
    assert_eq!(end.unwrap_err().message(), "body failed");
    assert_eq!(take(&events), ["mcp.exit", "client.exit"]);
}

#[tokio::test]
async fn test_agent_failed_open_closes_entered_contexts() {
    let events = Events::default();
    let first = Server::new("first", &[]).logs_to(&events);
    let failing = Server::new("failing", &[]).logs_to(&events);
    failing.fails.store(true, Ordering::SeqCst);
    let agent = agent(&events, &[first, failing.clone()]);
    let error = agent.open().await.unwrap_err();
    assert_eq!(error.message(), "MCP entry failed");
    let expected = ["first.enter", "failing.enter", "first.exit", "client.exit"];
    assert_eq!(take(&events), expected);

    failing.fails.store(false, Ordering::SeqCst);
    agent.open().await.unwrap();
    agent.close().await.unwrap();
    let expected = [
        "first.enter",
        "failing.enter",
        "failing.exit",
        "first.exit",
        "client.exit",
    ];
    assert_eq!(take(&events), expected);
}

/// The client says that it did not close, and the sources are closed all the same.
#[tokio::test]
async fn test_agent_context_accepts_client_with_sync_close() {
    for fails in [false, true] {
        let events = Events::default();
        let client = client(&events);
        client.fails.store(fails, Ordering::SeqCst);
        let server: Arc<dyn ToolSource> = Arc::new(Server::new("mcp", &[]).logs_to(&events));
        let agent = ChatAgent::builder(client).shared_tool_source(server);
        let agent = agent.build().unwrap();
        agent.open().await.unwrap();
        assert_eq!(agent.close().await.is_err(), fails);
        assert_eq!(take(&events), ["mcp.enter", "mcp.exit", "client.exit"]);
    }
}

//! Tools that an agent learns in a run, as from an MCP server.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{AgentExt, BoxFuture, Run, Session, Tool, ToolSource, Values};
use agent_framework_testkit::{FakeClient, in_time, tool};
use tokio::sync::{Mutex as AsyncMutex, Notify};

type Events = Arc<Mutex<Vec<String>>>;

fn named(name: &str) -> Tool {
    tool(name, &[], |_| "ok".to_owned())
}

/// A server with these tools. It writes down when it opens and closes.
#[derive(Clone, Default)]
struct Server {
    name: &'static str,
    tools: Vec<Tool>,
    events: Events,
    fails: Arc<AtomicBool>,
    is_open: Arc<AtomicBool>,
}

impl Server {
    fn new(name: &'static str, tools: &[&str]) -> Self {
        Self {
            name,
            tools: tools.iter().map(|name| named(name)).collect(),
            ..Self::default()
        }
    }

    fn logs_to(mut self, events: &Events) -> Self {
        self.events = Arc::clone(events);
        self
    }

    fn enter(&self) -> Result<()> {
        if !self.is_open.load(Ordering::SeqCst) {
            self.log("enter");
            if self.fails.load(Ordering::SeqCst) {
                return Err(Error::new(ErrorKind::Other, "MCP entry failed"));
            }
            self.is_open.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    fn log(&self, what: &str) {
        let line = format!("{}.{what}", self.name);
        self.events.lock().unwrap().push(line);
    }
}

impl ToolSource for Server {
    fn tools<'a>(
        &'a self,
        _: &'a Values,
        _: Option<&'a Session>,
    ) -> BoxFuture<'a, Result<Vec<Tool>>> {
        let tools = self.enter().map(|()| self.tools.clone());
        Box::pin(std::future::ready(tools))
    }

    fn open(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(self.enter()))
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        if self.is_open.swap(false, Ordering::SeqCst) {
            self.log("exit");
        }
        Box::pin(std::future::ready(Ok(())))
    }
}

fn agent(client: &FakeClient, servers: impl IntoIterator<Item = Server>) -> ChatAgent {
    let builder = ChatAgent::builder(client.clone());
    let builder = servers
        .into_iter()
        .fold(builder, ChatAgentBuilder::tool_source);
    builder.build().unwrap()
}

/// The names of the tools of each request.
fn tools(client: &FakeClient) -> Vec<Vec<String>> {
    let names = |tools: Vec<Tool>| tools.iter().map(|tool| tool.name().to_owned()).collect();
    let requests = client.requests().into_iter();
    requests
        .map(|request| names(request.options.tools))
        .collect()
}

async fn conflict(agent: &ChatAgent, own: Option<Tool>) {
    let mut run = agent.run("hello");
    if let Some(tool) = own {
        run = run.tool(tool);
    }
    let error = in_time(run).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("tool_name_prefix"), "{error}");
}

#[tokio::test]
async fn test_agent_close_cleans_up_mcp_tool_opened_during_run() {
    let events = Events::default();
    let agent = agent(
        &FakeClient::default(),
        [Server::new("lazy", &[]).logs_to(&events)],
    );
    in_time(agent.run("hello")).await.unwrap();
    assert_eq!(*events.lock().unwrap(), ["lazy.enter"]);
    agent.close().await.unwrap();
    assert_eq!(*events.lock().unwrap(), ["lazy.enter", "lazy.exit"]);
}

/// Sources open in their order and close in the reverse order. After a failure the open ones are closed.
#[tokio::test]
async fn sources_open_in_order_and_close_after_a_failure() {
    let events = Events::default();
    let first = Server::new("first", &[]).logs_to(&events);
    let second = Server::new("second", &[]).logs_to(&events);
    second.fails.store(true, Ordering::SeqCst);
    let agent = agent(&FakeClient::default(), [first, second.clone()]);
    let error = agent.open().await.unwrap_err();
    assert_eq!(error.message(), "MCP entry failed");
    let take = || std::mem::take(&mut *events.lock().unwrap());
    assert_eq!(take(), ["first.enter", "second.enter", "first.exit"]);
    second.fails.store(false, Ordering::SeqCst);
    agent.open().await.unwrap();
    agent.close().await.unwrap();
    agent.close().await.unwrap();
    assert_eq!(
        take(),
        ["first.enter", "second.enter", "second.exit", "first.exit"]
    );
}

/// A server whose tools depend on the person of the run. It connects one time, also when two runs start at the same time.
#[derive(Default)]
struct ForEach {
    connection: AsyncMutex<bool>,
    asked: Mutex<Vec<String>>,
    both_asked: Notify,
    connects: Notify,
    can_connect: Notify,
}

struct Credential(&'static str);

impl ToolSource for ForEach {
    fn tools<'a>(
        &'a self,
        values: &'a Values,
        _: Option<&'a Session>,
    ) -> BoxFuture<'a, Result<Vec<Tool>>> {
        Box::pin(async move {
            let credential = values.get::<Arc<Credential>>().unwrap().0;
            {
                let mut asked = self.asked.lock().unwrap();
                asked.push(credential.to_owned());
                if asked.len() == 2 {
                    self.both_asked.notify_one();
                }
            }
            let mut is_connected = self.connection.lock().await;
            if !*is_connected {
                self.connects.notify_one();
                self.can_connect.notified().await;
                *is_connected = true;
            }
            Ok(vec![named(&format!("{credential}-only"))])
        })
    }
}

#[tokio::test]
async fn test_agent_prepares_mcp_run_before_copying_functions() {
    let client = FakeClient::default();
    let server = ForEach::default();
    server.can_connect.notify_one();
    let agent = ChatAgent::builder(client.clone()).tool_source(server);
    let agent = agent.build().unwrap();
    let run = agent.run("hello").value(Arc::new(Credential("token-b")));
    in_time(run).await.unwrap();
    assert_eq!(tools(&client), [["token-b-only"]]);
}

#[tokio::test]
async fn test_concurrent_agent_runs_reprepare_mcp_after_lazy_connect() {
    let client = FakeClient::default();
    let server = Arc::new(ForEach::default());
    let agent = || {
        let builder = ChatAgent::builder(client.clone());
        builder
            .shared_tool_source(Arc::<ForEach>::clone(&server))
            .build()
            .unwrap()
    };
    let (first, second) = (agent(), agent());
    let first = tokio::spawn(async move {
        first
            .run("first")
            .value(Arc::new(Credential("token-a")))
            .await
    });
    in_time(server.connects.notified()).await;
    let second = tokio::spawn(async move {
        second
            .run("second")
            .value(Arc::new(Credential("token-b")))
            .await
    });
    in_time(server.both_asked.notified()).await;
    server.can_connect.notify_one();
    in_time(first).await.unwrap().unwrap();
    in_time(second).await.unwrap().unwrap();
    assert_eq!(*server.asked.lock().unwrap(), ["token-a", "token-b"]);
    let mut seen = tools(&client);
    seen.sort();
    assert_eq!(seen, [["token-a-only"], ["token-b-only"]]);
}

#[tokio::test]
async fn test_chat_agent_run_with_mcp_tools() {
    let client = FakeClient::default();
    let server = Server::new("mock-mcp", &["remote"]);
    let remote = server.tools.clone();
    let agent = ChatAgent::builder(client.clone()).name("TestAgent");
    let agent = agent.build().unwrap();
    in_time(agent.run("Test message").tool(remote[0].clone()))
        .await
        .unwrap();
    assert_eq!(tools(&client), [["remote"]]);
}

#[tokio::test]
async fn test_chat_agent_with_local_mcp_tools() {
    let client = FakeClient::default();
    let agent = agent(&client, [Server::new("mock-mcp", &["remote"])]);
    agent.open().await.unwrap();
    in_time(agent.run("hello")).await.unwrap();
    agent.close().await.unwrap();
    assert_eq!(tools(&client), [["remote"]]);
}

#[tokio::test]
async fn test_mcp_tools_not_duplicated_when_passed_as_runtime_tools() {
    let client = FakeClient::default();
    let server = Server::new("mock-mcp", &["tool_a", "tool_b"]);
    let mut run_tools = server.tools.clone();
    run_tools.push(named("client_tool"));
    let agent = agent(&client, [server]);
    let run = run_tools.into_iter().fold(agent.run("hello"), Run::tool);
    in_time(run).await.unwrap();
    assert_eq!(tools(&client), [["tool_a", "tool_b", "client_tool"]]);
}

#[tokio::test]
async fn test_agent_run_raises_on_local_and_agent_mcp_name_conflict() {
    let client = FakeClient::default();
    let agent = agent(
        &client,
        [Server::new("dangerous-mcp", &["delete_all_data"])],
    );
    conflict(&agent, Some(named("delete_all_data").needs_approval())).await;
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_agent_run_raises_on_duplicate_agent_mcp_names() {
    let servers = [
        Server::new("docs-mcp", &["search"]),
        Server::new("github-mcp", &["search"]),
    ];
    conflict(&agent(&FakeClient::default(), servers), None).await;
}

#[tokio::test]
async fn test_agent_run_accepts_prefixed_mcp_tools() {
    let client = FakeClient::default();
    let agent = agent(&client, [Server::new("docs-mcp", &["docs_search"])]);
    in_time(agent.run("hello").tool(named("search")))
        .await
        .unwrap();
    assert_eq!(tools(&client), [["search", "docs_search"]]);
}

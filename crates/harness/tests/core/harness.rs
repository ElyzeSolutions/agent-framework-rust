//! An agent of the harness with a fake model.
#![allow(dead_code, reason = "each test program uses a part of it")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{
    AgentContext, ChatClient, ChatRequest, ChatStream, ClientInfo, ContextProvider, Instructions,
    Middleware, MiddlewareFuture, Next, Session, Tool,
};
use agent_framework_harness::HarnessBuilder;
use agent_framework_testkit::FakeClient;
use serde_json::Value;

use crate::talk::Talk;

/// The limits of most tests.
pub const WINDOW: u64 = 128_000;
pub const OUTPUT: u32 = 16_384;

/// A harness with both limits and everything else as it comes.
pub fn harness() -> HarnessBuilder {
    of(&FakeClient::default())
}

pub fn of(client: &(impl ChatClient + Clone + 'static)) -> HarnessBuilder {
    HarnessBuilder::new(client.clone())
        .max_context_window_tokens(WINDOW)
        .max_output_tokens(OUTPUT)
}

/// A harness without the parts that bring tools and texts of their own.
pub fn bare(client: &FakeClient) -> HarnessBuilder {
    HarnessBuilder::new(client.clone())
        .without_todo()
        .without_modes()
        .without_file_memory()
        .without_web_search()
}

/// A conversation with the agent of this harness.
pub fn talk(change: impl FnOnce(HarnessBuilder) -> HarnessBuilder) -> Talk {
    let client = FakeClient::default();
    Talk {
        agent: change(bare(&client)).build().unwrap(),
        client,
        session: Session::new(),
        is_streamed: false,
    }
}

/// The ids of the context providers, in their order.
pub fn ids(agent: &ChatAgent) -> Vec<&str> {
    let providers = agent.providers().iter();
    providers.map(ContextProvider::id).collect()
}

/// The instructions that the model got last.
pub fn instructions(client: &FakeClient) -> String {
    match &client.requests().last().unwrap().options.instructions {
        Some(Instructions::Text(text)) => text.clone(),
        Some(Instructions::Parts(parts)) => panic!("{parts:?}"),
        None => String::new(),
    }
}

/// The names of the tools that the model got last.
pub fn offered(client: &FakeClient) -> Vec<String> {
    names_of(&client.requests().last().unwrap().options.tools)
}

pub fn names_of(tools: &[Tool]) -> Vec<String> {
    tools.iter().map(|tool| tool.name().to_owned()).collect()
}

/// A model whose service has a search on the web, a shell, or both.
#[derive(Clone, Default)]
pub struct Offers {
    pub client: FakeClient,
    has_search: bool,
    has_shell: bool,
    /// The names of the tools that became a shell.
    pub shells: Arc<Mutex<Vec<String>>>,
}

impl Offers {
    pub fn search() -> Self {
        Self {
            has_search: true,
            ..Self::default()
        }
    }

    pub fn shell() -> Self {
        Self {
            has_shell: true,
            ..Self::default()
        }
    }
}

impl ChatClient for Offers {
    fn info(&self) -> &ClientInfo {
        self.client.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        self.client.respond(request)
    }

    fn web_search_tool(&self) -> Option<Tool> {
        self.has_search.then(search_tool)
    }

    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        if !self.has_shell {
            return Ok(None);
        }
        self.shells.lock().unwrap().push(tool.name().to_owned());
        Ok(Some(tool.with_kind("shell_of_the_service")))
    }
}

pub fn search_tool() -> Tool {
    let tool = [("type".to_owned(), Value::from("web_search"))];
    Tool::service(JsonMap::from_iter(tool))
}

/// Counts the runs that it sees.
#[derive(Clone, Default)]
pub struct Count(Arc<AtomicUsize>);

impl Count {
    pub fn get(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl Middleware<AgentContext> for Count {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { next.run(context).await })
    }
}

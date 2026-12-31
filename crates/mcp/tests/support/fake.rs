//! An MCP server in memory.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_mcp::{
    CallProgress, LinkFacts, LinkSetup, ListWatch, McpConnector, McpError, McpHost, McpLink,
    McpRequest, McpServer, McpServerBuilder, Notice, Target,
};
use http::HeaderMap;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::gate::Gate;
use super::object;

type Answer = Result<Value, McpError>;
type Handler = Arc<dyn Fn(JsonMap) -> BoxFuture<'static, Answer> + Send + Sync>;

/// One request that arrived.
#[derive(Clone)]
pub struct Seen {
    pub method: &'static str,
    pub params: JsonMap,
    /// The number of the connection, from 1.
    pub link: usize,
    pub headers: HeaderMap,
}

#[derive(Default)]
struct State {
    facts: Mutex<LinkFacts>,
    target: Option<Target>,
    seen: Mutex<Vec<Seen>>,
    handlers: Mutex<HashMap<&'static str, Handler>>,
    next: Mutex<HashMap<&'static str, VecDeque<Answer>>>,
    connects: AtomicUsize,
    connect_errors: Mutex<VecDeque<McpError>>,
    connect_gate: Mutex<Option<Gate>>,
    close_gates: Mutex<HashMap<usize, Gate>>,
    links: Mutex<Vec<Arc<FakeLink>>>,
    setups: Mutex<Vec<LinkSetup>>,
    watch_errors: Mutex<VecDeque<McpError>>,
    watches: Mutex<Vec<mpsc::UnboundedSender<Notice>>>,
    progress: Mutex<Vec<CallProgress>>,
    /// What happened, in order: connect, watch, watch closed, closed.
    log: Mutex<Vec<String>>,
}

/// The server and its answers. A copy is the same server.
#[derive(Clone, Default)]
pub struct FakeServer(Arc<State>);

/// One connection.
pub struct FakeLink {
    server: FakeServer,
    facts: LinkFacts,
    number: usize,
    setup: LinkSetup,
    is_closed: AtomicBool,
}

struct NoHost;

impl McpHost for NoHost {
    fn sample(&self, _request: JsonMap) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        Box::pin(async { Err(McpError::rpc(-1, "no host")) })
    }

    fn notice(&self, _notice: Notice) {}
}

/// The definition of a tool without arguments.
pub fn tool(name: &str) -> Value {
    tool_with(name, json!({"type": "object", "properties": {}}))
}

pub fn tool_with(name: &str, schema: Value) -> Value {
    json!({"name": name, "description": format!("Tool {name}"), "inputSchema": schema})
}

pub fn prompt(name: &str) -> Value {
    json!({"name": name, "description": format!("Prompt {name}")})
}

pub fn text_result(text: &str) -> Value {
    json!({"content": [{"type": "text", "text": text}]})
}

/// A server with a new protocol, tools and prompts, and empty lists.
impl FakeServer {
    pub fn new() -> Self {
        let server = Self::default();
        server.change_facts(|facts| {
            facts.protocol_version = Some("2026-07-28".into());
            facts.tools = true;
            facts.prompts = true;
        });
        server
            .on("tools/list", |_| Ok(json!({"tools": []})))
            .on("prompts/list", |_| Ok(json!({"prompts": []})))
            .on("ping", |_| Ok(json!({})))
            .on("tools/call", |_| Ok(text_result("ok")))
    }

    /// The same with the old protocol.
    pub fn legacy() -> Self {
        let server = Self::new();
        server.change_facts(|facts| {
            facts.protocol_version = Some("2025-11-25".into());
            facts.is_legacy = true;
        });
        server
    }

    /// A server that says it is at this place.
    pub fn at(target: Target) -> Self {
        let state = State {
            target: Some(target),
            ..State::default()
        };
        let place = Self(Arc::new(state));
        let model = Self::new();
        *place.0.facts.lock().unwrap() = model.0.facts.lock().unwrap().clone();
        *place.0.handlers.lock().unwrap() = model.0.handlers.lock().unwrap().clone();
        place
    }

    pub fn change_facts(&self, change: impl FnOnce(&mut LinkFacts)) {
        change(&mut self.0.facts.lock().unwrap());
    }

    /// Answers all requests of a method.
    pub fn on(
        self,
        method: &'static str,
        answer: impl Fn(JsonMap) -> Answer + Send + Sync + 'static,
    ) -> Self {
        self.on_async(method, move |params| {
            let answer = answer(params);
            async move { answer }
        })
    }

    pub fn on_async<B>(
        self,
        method: &'static str,
        answer: impl Fn(JsonMap) -> B + Send + Sync + 'static,
    ) -> Self
    where
        B: Future<Output = Answer> + Send + 'static,
    {
        let handler: Handler = Arc::new(move |params| Box::pin(answer(params)));
        self.0.handlers.lock().unwrap().insert(method, handler);
        self
    }

    /// Answers the next request of a method, before the usual answer.
    pub fn next(&self, method: &'static str, answer: Answer) -> &Self {
        let mut next = self.0.next.lock().unwrap();
        next.entry(method).or_default().push_back(answer);
        drop(next);
        self
    }

    pub fn with_tools(self, tools: impl IntoIterator<Item = Value>) -> Self {
        let tools: Vec<_> = tools.into_iter().collect();
        self.on("tools/list", move |_| Ok(json!({"tools": tools})))
    }

    pub fn with_prompts(self, prompts: impl IntoIterator<Item = Value>) -> Self {
        let prompts: Vec<_> = prompts.into_iter().collect();
        self.on("prompts/list", move |_| Ok(json!({"prompts": prompts})))
    }

    pub fn set_tools(&self, tools: impl IntoIterator<Item = Value>) {
        drop(self.clone().with_tools(tools));
    }

    pub fn set_prompts(&self, prompts: impl IntoIterator<Item = Value>) {
        drop(self.clone().with_prompts(prompts));
    }

    pub fn set_pages(&self, method: &'static str, pages: Vec<Vec<Value>>) {
        drop(self.clone().with_pages(method, pages));
    }

    /// Pages of a list. The cursor of page n is `page-n`.
    pub fn with_pages(self, method: &'static str, pages: Vec<Vec<Value>>) -> Self {
        let key = method.trim_end_matches("/list");
        self.on(method, move |params| {
            let cursor = params.get("cursor").and_then(Value::as_str);
            let index = cursor.map_or(0, |cursor| {
                cursor.trim_start_matches("page-").parse::<usize>().unwrap() - 1
            });
            let mut page = json!({ key: pages[index] });
            if index + 1 < pages.len() {
                page["nextCursor"] = format!("page-{}", index + 2).into();
            }
            Ok(page)
        })
    }

    pub fn fail_connect(&self, error: McpError) -> &Self {
        self.0.connect_errors.lock().unwrap().push_back(error);
        self
    }

    /// Stops the next connections at this door.
    pub fn stop_connects(&self, gate: &Gate) {
        *self.0.connect_gate.lock().unwrap() = Some(gate.clone());
    }

    /// Stops the close of the link with this number at this door.
    pub fn stop_close(&self, number: usize, gate: &Gate) {
        let mut gates = self.0.close_gates.lock().unwrap();
        gates.insert(number, gate.clone());
    }

    pub fn fail_watch(&self, error: McpError) -> &Self {
        self.0.watch_errors.lock().unwrap().push_back(error);
        self
    }

    pub fn connects(&self) -> usize {
        self.0.connects.load(Ordering::SeqCst)
    }

    pub fn log(&self) -> Vec<String> {
        self.0.log.lock().unwrap().clone()
    }

    /// Who listens to the newest call that has a listener.
    pub fn listener(&self) -> CallProgress {
        let listeners = self.0.progress.lock().unwrap();
        listeners.last().expect("nobody listens").clone()
    }

    pub fn count_listeners(&self) -> usize {
        self.0.progress.lock().unwrap().len()
    }

    fn write(&self, line: impl Into<String>) {
        self.0.log.lock().unwrap().push(line.into());
    }

    pub fn seen(&self, method: &str) -> Vec<Seen> {
        let seen = self.0.seen.lock().unwrap();
        seen.iter()
            .filter(|seen| seen.method == method)
            .cloned()
            .collect()
    }

    pub fn methods(&self) -> Vec<&'static str> {
        self.0
            .seen
            .lock()
            .unwrap()
            .iter()
            .map(|seen| seen.method)
            .collect()
    }

    pub fn count(&self, method: &str) -> usize {
        self.seen(method).len()
    }

    /// The parameters of the last request of a method.
    pub fn last(&self, method: &str) -> JsonMap {
        self.seen(method).pop().expect("no request").params
    }

    pub fn setup(&self) -> LinkSetup {
        self.0
            .setups
            .lock()
            .unwrap()
            .last()
            .expect("no connection")
            .clone()
    }

    /// Tells the program something, over the newest connection.
    pub fn tell(&self, notice: Notice) {
        self.setup().host.notice(notice);
    }

    /// Tells something over the newest stream of changes.
    pub fn tell_watch(&self, notice: Notice) {
        let watches = self.0.watches.lock().unwrap();
        watches.last().expect("no stream").send(notice).unwrap();
    }

    pub fn end_watch(&self) {
        self.0.watches.lock().unwrap().clear();
    }

    /// Asks the model of the program, as a server does.
    pub async fn sample(&self, request: Value) -> Result<JsonMap, McpError> {
        let host = self.setup().host;
        host.sample(object(request)).await
    }

    /// Ends all connections from the side of the server.
    pub fn drop_links(&self) {
        for link in self.0.links.lock().unwrap().iter() {
            link.is_closed.store(true, Ordering::SeqCst);
        }
    }

    fn open(&self, setup: LinkSetup) -> Arc<FakeLink> {
        let number = self.0.connects.fetch_add(1, Ordering::SeqCst) + 1;
        self.0.setups.lock().unwrap().push(setup.clone());
        let link = Arc::new(FakeLink {
            server: self.clone(),
            facts: self.0.facts.lock().unwrap().clone(),
            number,
            setup,
            is_closed: AtomicBool::new(false),
        });
        self.0.links.lock().unwrap().push(Arc::clone(&link));
        self.write(format!("connect {number}"));
        link
    }

    /// A builder for a server that connects here.
    pub fn builder(&self) -> McpServerBuilder {
        McpServer::from_connector("test", Arc::new(self.clone()))
    }

    pub fn server(&self) -> McpServer {
        self.builder().build().unwrap()
    }

    /// An open connection that belongs to the program.
    pub fn given_link(&self) -> Arc<FakeLink> {
        self.open(LinkSetup::new(Arc::new(NoHost)))
    }

    pub fn over_given_link(&self) -> McpServerBuilder {
        McpServer::from_link("test", self.given_link())
    }
}

impl McpConnector for FakeServer {
    fn target(&self) -> &Target {
        self.0.target.as_ref().unwrap_or(&Target::Other)
    }

    fn connect(&self, setup: LinkSetup) -> BoxFuture<'_, Result<Arc<dyn McpLink>, McpError>> {
        Box::pin(async move {
            // A real connection takes at least one turn of the runtime.
            tokio::task::yield_now().await;
            let gate = self.0.connect_gate.lock().unwrap().clone();
            if let Some(gate) = gate {
                gate.pass().await;
            }
            let error = self.0.connect_errors.lock().unwrap().pop_front();
            if let Some(error) = error {
                self.write("connect failed");
                self.0.setups.lock().unwrap().push(setup);
                return Err(error);
            }
            let link: Arc<dyn McpLink> = self.open(setup);
            Ok(link)
        })
    }
}

impl McpLink for FakeLink {
    fn facts(&self) -> &LinkFacts {
        &self.facts
    }

    fn request(&self, request: McpRequest) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        let (method, params) = (request.method(), request.params());
        Box::pin(async move {
            tokio::task::yield_now().await;
            let state = &self.server.0;
            state.seen.lock().unwrap().push(Seen {
                method,
                params: params.clone(),
                link: self.number,
                headers: self.setup.headers.get(),
            });
            if self.is_closed.load(Ordering::SeqCst) {
                return Err(McpError::Closed);
            }
            let next = state
                .next
                .lock()
                .unwrap()
                .get_mut(method)
                .and_then(VecDeque::pop_front);
            let handler = state.handlers.lock().unwrap().get(method).cloned();
            let answer = match (next, handler) {
                (Some(answer), _) => answer,
                (None, Some(handler)) => handler(params).await,
                (None, None) => Err(McpError::rpc(-32601, format!("Unknown method {method}"))),
            };
            if matches!(answer, Err(McpError::Closed | McpError::Lost)) {
                self.is_closed.store(true, Ordering::SeqCst);
            }
            answer.map(object)
        })
    }

    fn request_with_progress(
        &self,
        request: McpRequest,
        progress: CallProgress,
    ) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        self.server.0.progress.lock().unwrap().push(progress);
        self.request(request)
    }

    fn watch(&self) -> BoxFuture<'_, Result<Box<dyn ListWatch>, McpError>> {
        Box::pin(async move {
            let state = &self.server.0;
            let error = state.watch_errors.lock().unwrap().pop_front();
            if let Some(error) = error {
                self.server.write("watch failed");
                return Err(error);
            }
            let (sender, notices) = mpsc::unbounded_channel();
            state.watches.lock().unwrap().push(sender);
            self.server.write(format!("watch {}", self.number));
            let server = self.server.clone();
            let watch: Box<dyn ListWatch> = Box::new(FakeWatch { notices, server });
            Ok(watch)
        })
    }

    fn is_closed(&self) -> bool {
        self.is_closed.load(Ordering::SeqCst)
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.is_closed.store(true, Ordering::SeqCst);
            let gate = {
                let gates = self.server.0.close_gates.lock().unwrap();
                gates.get(&self.number).cloned()
            };
            if let Some(gate) = gate {
                gate.pass().await;
            }
            self.server.write(format!("close {}", self.number));
        })
    }
}

struct FakeWatch {
    notices: mpsc::UnboundedReceiver<Notice>,
    server: FakeServer,
}

impl ListWatch for FakeWatch {
    fn next(&mut self) -> BoxFuture<'_, Option<Notice>> {
        Box::pin(self.notices.recv())
    }

    fn close(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async { self.notices.close() })
    }
}

impl Drop for FakeWatch {
    fn drop(&mut self) {
        self.server.write("watch ended");
    }
}

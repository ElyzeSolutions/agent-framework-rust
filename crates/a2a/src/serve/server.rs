//! The ready server.

use std::collections::HashMap;
use std::fmt;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use a2a::{A2AError, AgentCapabilities, AgentCard, Message, SendMessageRequest, StreamResponse};
use a2a_server::agent_card::{StaticAgentCard, agent_card_router};
use a2a_server::{
    AgentExecutor, DefaultRequestHandler, ExecutorContext, ServiceParams, TaskStore, jsonrpc, rest,
};
use agent_framework_core::BoxFuture;
use futures_util::stream::BoxStream;

use super::handler::{keeping, reader_of};
use super::pace::{MOST_WAITING_BYTES, Paces, WAITING_BYTES};
use super::store::SharedTaskStore;
use super::{A2AExecutor, IsolatedTaskStore, MemoryTaskStore, OwnedTaskStore};

/// How many tasks that ended the ready store keeps.
const KEPT_TASKS: usize = 1000;
/// The most bytes of the tasks that ended or wait for an answer in the ready store.
const KEPT_BYTES: usize = 1024 * 1024 * 1024;
/// How long the tasks of a caller stay ready after its last call. A run can begin a moment after the call.
const GRACE: Duration = Duration::from_secs(60);

type Decide =
    dyn Fn(&SendMessageRequest) -> BoxFuture<'static, Result<bool, A2AError>> + Send + Sync;
type StoreOf = dyn Fn(Option<&str>) -> Arc<dyn TaskStore> + Send + Sync;
type Caller = dyn Fn(&ServiceParams) -> Result<String, A2AError> + Send + Sync;

/// What a caller gets as the answer.
#[derive(Clone, Default)]
#[non_exhaustive]
pub enum Answers {
    /// A task. The caller sees how it goes on, can cancel it, and can come back later.
    #[default]
    Tasks,
    /// One message, when the agent is ready. The server knows no tasks.
    Messages,
    /// The function decides for each new message: `true` for a task. A message to a task that is there does not ask it.
    Decide(Arc<Decide>),
}

impl Answers {
    /// A task for each new message for which the function gives `true`, and a message for the others.
    ///
    /// ```
    /// use agent_framework_a2a::Answers;
    ///
    /// let answers = Answers::tasks_when(|request| {
    ///     let is_long = request.message.parts.len() > 1;
    ///     async move { Ok(is_long) }
    /// });
    /// assert_eq!(answers.to_string(), "dynamic");
    /// ```
    pub fn tasks_when<F>(decide: impl Fn(&SendMessageRequest) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<bool, A2AError>> + Send + 'static,
    {
        Self::Decide(Arc::new(move |request| Box::pin(decide(request))))
    }
}

impl fmt::Display for Answers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Tasks => "task",
            Self::Messages => "message",
            Self::Decide(_) => "dynamic",
        })
    }
}

impl fmt::Debug for Answers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Answers({self})")
    }
}

impl PartialEq for Answers {
    /// Two functions are the same when one is a clone of the other.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Tasks, Self::Tasks) | (Self::Messages, Self::Messages) => true,
            (Self::Decide(one), Self::Decide(other)) => Arc::ptr_eq(one, other),
            _ => false,
        }
    }
}

/// Offers an agent over the A2A protocol.
///
/// It is a [`RequestHandler`](a2a_server::RequestHandler) for each binding of the SDK. [`router`](Self::router) gives a service for
/// HTTP. The server checks no sign-in: put a layer of your program around the service.
///
/// ```no_run
/// # use agent_framework_a2a::{A2AExecutor, A2AServer, protocol::AgentCard};
/// # use agent_framework_core::{Agent, types::Result};
/// # fn example(agent: impl Agent + 'static, card: AgentCard) -> Result<axum::Router> {
/// let executor = A2AExecutor::builder(agent).build()?;
/// Ok(A2AServer::builder(executor).card(card).build().router())
/// # }
/// ```
///
/// A clone is the same server.
#[derive(Clone)]
pub struct A2AServer(pub(super) Arc<Shared>);

/// Who does the work of a task.
#[derive(Clone)]
pub(super) enum Worker {
    Agent(A2AExecutor),
    Own(Arc<dyn AgentExecutor>),
}

/// Where the tasks live.
enum Stores {
    /// One store for all callers.
    Shared(SharedTaskStore),
    /// A store for each caller.
    Each(Arc<StoreOf>),
}

pub(super) struct Shared {
    pub worker: Worker,
    pub answers: Answers,
    stores: Stores,
    caller: Option<Arc<Caller>>,
    card: Option<AgentCard>,
    capabilities: AgentCapabilities,
    input_modes: Vec<String>,
    /// How many bytes of events may wait for one reader.
    pub waiting_bytes: u32,
    /// The tasks of the callers that are here now.
    callers: Mutex<HashMap<Option<String>, Arc<Tasks>>>,
}

/// The tasks of one caller.
pub(super) struct Tasks {
    pub handler: DefaultRequestHandler,
    pub paces: Paces,
    /// Each run has a clone.
    runs: Arc<()>,
    used: Mutex<Instant>,
}

impl Tasks {
    fn is_used(self: &Arc<Self>) -> bool {
        let used = *self.used.lock().unwrap_or_else(PoisonError::into_inner);
        // The list, and here the executor in the handler, always have one.
        Arc::strong_count(self) > 1 || Arc::strong_count(&self.runs) > 2 || used.elapsed() < GRACE
    }
}

impl A2AServer {
    /// Starts the settings of a server.
    pub fn builder(executor: A2AExecutor) -> A2AServerBuilder {
        A2AServerBuilder::new(Worker::Agent(executor))
    }

    /// Starts the settings of a server whose tasks an executor of your own works on.
    ///
    /// Its answer is always a task, whatever [`answers`](A2AServerBuilder::answers) says. The executor gets the headers of the request in
    /// [`ExecutorContext::service_params`], and it must keep the conversations of the callers apart itself.
    pub fn with_executor(executor: impl AgentExecutor) -> A2AServerBuilder {
        A2AServerBuilder::new(Worker::Own(Arc::new(executor)))
    }

    /// A service for HTTP: JSON-RPC at `/`, HTTP+JSON at its own paths, and the card at `/.well-known/agent-card.json` when there is
    /// one. It is a `tower` service, and it fits into a router of `axum` with `nest` or `merge`.
    pub fn router(&self) -> axum::Router {
        let router = self.json_rpc().merge(self.http_json());
        match &self.0.card {
            Some(card) => {
                let card = StaticAgentCard::new(card.clone());
                router.merge(agent_card_router(Arc::new(card)))
            }
            None => router,
        }
    }

    /// Only the binding `JSONRPC`.
    pub fn json_rpc(&self) -> axum::Router {
        jsonrpc::jsonrpc_router(Arc::new(self.clone()))
    }

    /// Only the binding `HTTP+JSON`.
    pub fn http_json(&self) -> axum::Router {
        rest::rest_router(Arc::new(self.clone()))
    }

    /// Who asks. Without a rule nobody knows, and all callers share one space.
    pub(super) fn caller(&self, params: &ServiceParams) -> Result<Option<String>, A2AError> {
        let Some(rule) = &self.0.caller else {
            return Ok(None);
        };
        let caller = rule(params)?;
        if caller.trim().is_empty() {
            let text = "Agent isolation key is required but was not provided.";
            return Err(A2AError::invalid_request(text));
        }
        Ok(Some(caller))
    }

    pub(super) fn check_streaming(&self) -> Result<(), A2AError> {
        if self.0.capabilities.streaming == Some(false) {
            let text = "the agent card does not declare streaming";
            return Err(A2AError::unsupported_operation(text));
        }
        Ok(())
    }

    /// The same rule as for a task: a part without a type is always good.
    pub(super) fn check_modes(&self, message: &Message) -> Result<(), A2AError> {
        let modes = &self.0.input_modes;
        let mut named = message
            .parts
            .iter()
            .filter_map(|part| part.media_type.as_ref());
        if modes.is_empty() || named.all(|name| name.is_empty() || modes.contains(name)) {
            return Ok(());
        }
        Err(A2AError::content_type_not_supported())
    }

    /// The tasks of the caller.
    pub(super) fn tasks(&self, caller: Option<String>) -> Arc<Tasks> {
        let shared = &self.0;
        let mut callers = shared
            .callers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(tasks) = callers.get(&caller) {
            *tasks.used.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
            return Arc::clone(tasks);
        }
        callers.retain(|_, tasks| tasks.is_used());
        let runs = Arc::new(());
        let paces = Paces::default();
        let executor = ForCaller {
            worker: shared.worker.clone(),
            caller: caller.clone(),
            runs: Arc::clone(&runs),
            paces: paces.clone(),
        };
        let store = match &shared.stores {
            Stores::Shared(store) => IsolatedTaskStore::for_caller(store.clone(), caller.clone()),
            Stores::Each(make) => {
                let store = SharedTaskStore::Any(make(caller.as_deref()));
                IsolatedTaskStore::for_caller(store, None)
            }
        };
        let handler = DefaultRequestHandler::new(executor, store)
            .with_capabilities(shared.capabilities.clone())
            .with_default_input_modes(shared.input_modes.clone());
        let tasks = Arc::new(Tasks {
            handler,
            paces,
            runs,
            used: Mutex::new(Instant::now()),
        });
        callers.insert(caller, Arc::clone(&tasks));
        tasks
    }
}

/// The executor for one caller.
struct ForCaller {
    worker: Worker,
    caller: Option<String>,
    runs: Arc<()>,
    paces: Paces,
}

#[async_trait::async_trait]
impl AgentExecutor for ForCaller {
    fn execute(
        &self,
        context: ExecutorContext,
    ) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
        let reader = reader_of(&context.service_params).map(str::to_owned);
        let names = reader.into_iter().chain([context.task_id.clone()]);
        let names = names.collect();
        let events = match &self.worker {
            Worker::Agent(executor) => executor.start(context, self.caller.clone()),
            Worker::Own(executor) => executor.execute(context),
        };
        let events = self.paces.hold(events, names);
        keeping(events, Arc::clone(&self.runs))
    }

    fn cancel(
        &self,
        context: ExecutorContext,
    ) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
        match &self.worker {
            Worker::Agent(executor) => executor.cancel_for(context, self.caller.as_deref()),
            Worker::Own(executor) => executor.cancel(context),
        }
    }
}

/// The settings of an [`A2AServer`].
#[must_use = "a builder makes nothing before `build`"]
pub struct A2AServerBuilder {
    worker: Worker,
    answers: Answers,
    stores: Option<Stores>,
    caller: Option<Arc<Caller>>,
    card: Option<AgentCard>,
    capabilities: Option<AgentCapabilities>,
    input_modes: Vec<String>,
    waiting_bytes: u32,
}

impl A2AServerBuilder {
    fn new(worker: Worker) -> Self {
        Self {
            worker,
            answers: Answers::default(),
            stores: None,
            caller: None,
            card: None,
            capabilities: None,
            input_modes: Vec::new(),
            waiting_bytes: WAITING_BYTES,
        }
    }

    /// What a caller gets as the answer. Without this setting it is a task.
    pub fn answers(mut self, answers: Answers) -> Self {
        self.answers = answers;
        self
    }

    /// Where the tasks live. Without this setting they live in memory, and only the last 1000 tasks that ended stay. With
    /// the tasks that wait for an answer they have at most 1 GiB, see [`MemoryTaskStore::with_byte_limit`].
    ///
    /// With [`isolate_by`](Self::isolate_by), a list without a conversation reads all pages of this store. For a store with many tasks use
    /// [`owned_task_store`](Self::owned_task_store).
    pub fn task_store(mut self, store: Arc<dyn TaskStore>) -> Self {
        self.stores = Some(Stores::Shared(SharedTaskStore::Any(store)));
        self
    }

    /// Asks for the store of each caller of [`isolate_by`](Self::isolate_by). The function keeps the callers apart, so the store sees the
    /// ids as the caller knows them. The server asks again when a caller comes back later, so two stores of one caller must have the
    /// same tasks.
    pub fn task_store_for(
        mut self,
        store: impl Fn(Option<&str>) -> Arc<dyn TaskStore> + Send + Sync + 'static,
    ) -> Self {
        self.stores = Some(Stores::Each(Arc::new(store)));
        self
    }

    /// The same as [`task_store`](Self::task_store) for a store that finds the tasks of one caller by itself.
    pub fn owned_task_store(mut self, store: Arc<dyn OwnedTaskStore>) -> Self {
        self.stores = Some(Stores::Shared(SharedTaskStore::Owned(store)));
        self
    }

    /// Keeps callers apart: each one sees only its own tasks and conversations. A server for several people needs this rule, because
    /// the id of a conversation is no proof.
    ///
    /// The rule gets the headers of the request, with names in small letters, and gives the name of the caller. It must check them, or
    /// read one that a layer of your program sets after the sign-in. An error refuses the request.
    pub fn isolate_by(
        mut self,
        caller: impl Fn(&ServiceParams) -> Result<String, A2AError> + Send + Sync + 'static,
    ) -> Self {
        self.caller = Some(Arc::new(caller));
        self
    }

    /// The card of the agent. The service shows it to everybody, and its capabilities count.
    pub fn card(mut self, card: AgentCard) -> Self {
        self.card = Some(card);
        self
    }

    /// What the server can do. They win over the ones of the card.
    pub fn capabilities(mut self, capabilities: AgentCapabilities) -> Self {
        self.capabilities = Some(capabilities);
        self
    }

    /// The media types that a part of a message may have. A part without a type is always good. Without this setting each type is.
    pub fn input_modes<M: Into<String>>(mut self, modes: impl IntoIterator<Item = M>) -> Self {
        self.input_modes = modes.into_iter().map(Into::into).collect();
        self
    }

    /// How many bytes of events may wait for one reader of a stream. Without this setting it is 8 MiB, and it is never more than 256 MiB.
    /// One event can be bigger.
    ///
    /// A reader that is further behind holds the agent for up to 5 seconds. Then its stream ends with an error. The task goes on, so the
    /// reader can get it or subscribe to it again. Each stream has its own limit: the service in front decides how many can be open.
    pub fn waiting_bytes(mut self, bytes: NonZeroU32) -> Self {
        self.waiting_bytes = bytes.get().min(MOST_WAITING_BYTES);
        self
    }

    /// Makes the server.
    #[must_use]
    pub fn build(self) -> A2AServer {
        let stores = self.stores.unwrap_or_else(|| {
            let store = MemoryTaskStore::new();
            let store = store
                .with_ended_limit(KEPT_TASKS)
                .with_byte_limit(KEPT_BYTES);
            Stores::Shared(SharedTaskStore::Owned(Arc::new(store)))
        });
        let of_card = self.card.as_ref().map(|card| card.capabilities.clone());
        let capabilities = self.capabilities.or(of_card).unwrap_or_default();
        let answers = match self.worker {
            Worker::Agent(_) => self.answers,
            Worker::Own(_) => Answers::Tasks,
        };
        A2AServer(Arc::new(Shared {
            worker: self.worker,
            answers,
            stores,
            caller: self.caller,
            card: self.card,
            capabilities,
            input_modes: self.input_modes,
            waiting_bytes: self.waiting_bytes,
            callers: Mutex::default(),
        }))
    }
}

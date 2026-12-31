//! A Functions host in a test: it keeps the states of the entities and calls the app as the real one does.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_azurefunctions::{
    AppHandler, AppSettings, FunctionApp, HttpReply, HttpRequest,
};
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result, Role};
use agent_framework_core::{Agent, AgentInfo, AgentStream, BoxFuture, RunRequest};
use agent_framework_durable::backend::{EntitySignal, OrchestrationInfo, RunStart};
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::durabletask::wire::operation_result::ResultType;
use agent_framework_durable::durabletask::wire::{
    EntityBatchRequest, EntityBatchResult, OperationRequest,
};
use agent_framework_durable::{Backend, DurableClient, Polling};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

/// An agent that repeats the last message, or fails.
pub struct Echo {
    info: AgentInfo,
    fails: bool,
}

impl Echo {
    pub fn named(name: &str) -> Arc<dyn Agent> {
        Self::make(Some(name), None, false)
    }

    pub fn described(name: &str, description: &str) -> Arc<dyn Agent> {
        Self::make(Some(name), Some(description), false)
    }

    pub fn failing(name: &str) -> Arc<dyn Agent> {
        Self::make(Some(name), None, true)
    }

    pub fn without_name() -> Arc<dyn Agent> {
        Self::make(None, None, false)
    }

    fn make(name: Option<&str>, description: Option<&str>, fails: bool) -> Arc<dyn Agent> {
        let info = AgentInfo {
            name: name.map(Into::into),
            description: description.map(Into::into),
            ..AgentInfo::default()
        };
        Arc::new(Self { info, fails })
    }
}

impl Agent for Echo {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let text = request.input.last().map_or_default(Message::text);
        let answer = if self.fails {
            Err(Error::new(ErrorKind::Other, "Agent error"))
        } else {
            let message = Message::new(Role::ASSISTANT, vec![format!("echo: {text}").into()]);
            Ok(AgentResponse::new(vec![message]))
        };
        AgentStream::generate(|_| async move { answer })
    }
}

#[derive(Default)]
struct Desk {
    states: BTreeMap<String, String>,
    signals: Vec<EntitySignal>,
    reads: usize,
    /// What the next reads give. The last one stays.
    prepared: VecDeque<Read>,
}

/// One prepared read of a state.
#[derive(Clone)]
pub enum Read {
    /// This state. `CORRELATION` in it becomes the id of the request.
    State(Value),
    Text(&'static str),
    Missing,
    Offline,
}

/// The id of the request in a prepared state.
pub const CORRELATION: &str = "shared-correlation";

/// The host with one app.
#[derive(Clone)]
pub struct Host {
    pub app: AppHandler,
    desk: Arc<Mutex<Desk>>,
    /// A signal runs the entity before it returns. Without it, nobody does the work.
    works: bool,
}

impl Host {
    pub fn new(app: FunctionApp) -> Self {
        Self {
            app: app.into_handler().unwrap(),
            desk: Arc::default(),
            works: true,
        }
    }

    pub fn of(agent: Arc<dyn Agent>) -> Self {
        Self::new(app([agent]))
    }

    /// The entities never run.
    pub fn asleep(mut self) -> Self {
        self.works = false;
        self
    }

    /// The entities never run, and their states are these.
    pub fn reading(self, reads: impl IntoIterator<Item = Read>) -> Self {
        self.desk.lock().unwrap().prepared.extend(reads);
        self.asleep()
    }

    pub fn client(&self) -> DurableClient {
        let polling = Polling::every(Duration::from_millis(1), 3);
        DurableClient::new(self.clone()).with_polling(polling)
    }

    pub async fn run(&self, agent: &str, request: &HttpRequest) -> HttpReply {
        self.app.run_agent(agent, &self.client(), request).await
    }

    pub async fn tool(&self, agent: &str, context: &Value) -> Result<String> {
        let context = context.to_string();
        self.app.call_tool(agent, &self.client(), &context).await
    }

    pub fn signals(&self) -> Vec<EntitySignal> {
        self.desk.lock().unwrap().signals.clone()
    }

    /// The only signal.
    pub fn signal(&self) -> EntitySignal {
        let signals = self.signals();
        assert_eq!(signals.len(), 1);
        signals[0].clone()
    }

    pub fn reads(&self) -> usize {
        self.desk.lock().unwrap().reads
    }

    pub fn save(&self, entity: &str, state: &Value) {
        let mut desk = self.desk.lock().unwrap();
        desk.states.insert(entity.to_owned(), state.to_string());
    }

    pub fn saved(&self, entity: &str) -> Option<String> {
        self.desk.lock().unwrap().states.get(entity).cloned()
    }

    /// One operation of an entity with this state, as the host sends it to the function.
    pub async fn operation(
        &self,
        entity: &EntityId,
        operation: &str,
        input: Option<&Value>,
        state: Option<&str>,
    ) -> EntityBatchResult {
        let batch = EntityBatchRequest {
            instance_id: entity.to_string(),
            entity_state: state.map(str::to_owned),
            operations: vec![OperationRequest {
                operation: operation.to_owned(),
                request_id: "1".to_owned(),
                input: input.map(ToString::to_string),
                ..OperationRequest::default()
            }],
            ..EntityBatchRequest::default()
        };
        let (status, body) = self.app.invoke(entity.name(), &call(&batch)).await;
        assert_eq!(status, 200);
        answer(&body)
    }

    async fn operate(&self, signal: EntitySignal) {
        let id = signal.entity.to_string();
        let (state, input) = (self.saved(&id), signal.input.as_ref());
        let result = self
            .operation(&signal.entity, &signal.operation, input, state.as_deref())
            .await;
        let mut desk = self.desk.lock().unwrap();
        match result.entity_state {
            Some(state) => desk.states.insert(id, state),
            None => desk.states.remove(&id),
        };
    }
}

pub fn app(agents: impl IntoIterator<Item = Arc<dyn Agent>>) -> FunctionApp {
    app_with(AppSettings::default(), agents)
}

pub fn app_with(
    settings: AppSettings,
    agents: impl IntoIterator<Item = Arc<dyn Agent>>,
) -> FunctionApp {
    let mut app = FunctionApp::new(settings);
    for agent in agents {
        app.add_agent(agent).unwrap();
    }
    app
}

/// The names of the functions with this trigger.
pub fn functions(app: &FunctionApp, trigger: &str) -> Vec<String> {
    let functions = app.functions().unwrap();
    let found = functions.iter().filter(|one| one.trigger() == trigger);
    found.map(|one| one.name().to_owned()).collect()
}

/// The body of a call with this item of the scheduler.
pub fn call(item: &impl prost::Message) -> Vec<u8> {
    // The host writes a text as JSON inside of a JSON text.
    let text = json!(STANDARD.encode(item.encode_to_vec())).to_string();
    let body = json!({"Data": {"context": text}, "Metadata": {}});
    body.to_string().into_bytes()
}

/// The item in an answer to the host.
pub fn answer<T: prost::Message + Default>(body: &str) -> T {
    let body: Value = serde_json::from_str(body).unwrap();
    let text = body["ReturnValue"].as_str().unwrap();
    T::decode(STANDARD.decode(text).unwrap().as_slice()).unwrap()
}

impl Backend for Host {
    fn signal(&self, signal: EntitySignal) -> BoxFuture<'_, Result<()>> {
        self.desk.lock().unwrap().signals.push(signal.clone());
        Box::pin(async move {
            if self.works {
                self.operate(signal).await;
            }
            Ok(())
        })
    }

    fn entity<'a>(&'a self, entity: &'a EntityId) -> BoxFuture<'a, Result<Option<String>>> {
        let mut desk = self.desk.lock().unwrap();
        desk.reads += 1;
        let read = match desk.prepared.len() {
            0 | 1 => desk.prepared.front().cloned(),
            _ => desk.prepared.pop_front(),
        };
        let request = desk.signals.last().and_then(|one| one.input.clone());
        let state = match read {
            None => Ok(desk.states.get(&entity.to_string()).cloned()),
            Some(Read::State(state)) => {
                let id = request.unwrap()["correlationId"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                Ok(Some(state.to_string().replace(CORRELATION, &id)))
            }
            Some(Read::Text(text)) => Ok(Some(text.to_owned())),
            Some(Read::Missing) => Ok(None),
            Some(Read::Offline) => Err(Error::new(ErrorKind::Integration, "no connection")),
        };
        Box::pin(async { state })
    }

    fn start(&self, _: RunStart) -> BoxFuture<'_, Result<()>> {
        unused()
    }

    fn run<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Option<OrchestrationInfo>>> {
        unused()
    }

    fn raise<'a>(&'a self, _: &'a str, _: &'a str, _: Option<Value>) -> BoxFuture<'a, Result<()>> {
        unused()
    }

    fn terminate<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<()>> {
        unused()
    }

    fn purge<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<bool>> {
        unused()
    }
}

fn unused<T>() -> BoxFuture<'static, Result<T>> {
    panic!("an agent needs no orchestration")
}

/// The result of the only operation, or the kind and the text of its error.
pub fn outcome(batch: &EntityBatchResult) -> std::result::Result<Value, (String, String)> {
    assert_eq!(batch.results.len(), 1);
    match batch.results[0].result_type.clone().unwrap() {
        ResultType::Success(done) => {
            let text = done.result.unwrap_or_else(|| "null".to_owned());
            Ok(serde_json::from_str(&text).unwrap())
        }
        ResultType::Failure(failed) => {
            let details = failed.failure_details.unwrap();
            Err((details.error_type, details.error_message))
        }
    }
}

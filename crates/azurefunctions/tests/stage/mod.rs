//! A Functions host in a test that keeps the runs of workflows. It calls the functions of the app as the real one does, and the routes of
//! the app talk to it.

mod backend;
mod events;
mod parts;
mod routes;
mod states;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use agent_framework_azurefunctions::{AppHandler, FunctionApp};
use agent_framework_durable::backend::{OrchestrationInfo, RunFailure, RunPhase, RunStart};
use agent_framework_durable::durabletask::wire::history_event::EventType;
use agent_framework_durable::durabletask::wire::operation_result::ResultType;
use agent_framework_durable::durabletask::wire::{
    EntityBatchRequest, EntityBatchResult, HistoryEvent, OperationRequest, OrchestratorRequest,
    OrchestratorResponse, OrchestratorStartedEvent,
};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::host::{answer, call};

pub use events::Todo;
pub use parts::*;
pub use routes::*;
pub use states::*;

/// A copy is the same host.
#[derive(Clone)]
pub struct Stage {
    pub app: AppHandler,
    /// The function for each name of the scheduler.
    functions: Arc<HashMap<String, String>>,
    desk: Arc<Mutex<Desk>>,
}

#[derive(Default)]
struct Desk {
    runs: BTreeMap<String, Run>,
    entities: HashMap<String, String>,
    /// What the host must do, with the run that wants it.
    todo: VecDeque<(String, Todo)>,
    /// The states that a test prepared. Each look takes the first one, and the last one stays.
    prepared: HashMap<String, VecDeque<OrchestrationInfo>>,
    log: Log,
    is_offline: bool,
    /// The work that waits is done before a start or an answer returns.
    is_quick: bool,
    /// Nobody finds a run.
    is_blind: bool,
}

/// What happened, in its order.
#[derive(Clone, Default)]
pub struct Log {
    pub started: Vec<RunStart>,
    /// Each answer: the run, the event and the data.
    pub raised: Vec<(String, String, Value)>,
    pub ended: Vec<String>,
    /// Each step with its input.
    pub steps: Vec<(String, Value)>,
    /// Each entity that got a request, with the request.
    pub asked: Vec<(String, Value)>,
    /// Each status of each run.
    pub statuses: Vec<(String, Value)>,
    pub looks: usize,
}

/// One run with its history.
struct Run {
    name: String,
    version: String,
    /// The run that started this one, and the number of the task there.
    parent: Option<(String, i32)>,
    past: Vec<HistoryEvent>,
    phase: RunPhase,
    status: Option<Value>,
    output: Option<Value>,
    failure: Option<RunFailure>,
}

impl Stage {
    pub fn new(app: FunctionApp) -> Self {
        let app = app.into_handler().unwrap();
        let mut functions = HashMap::new();
        for function in app.functions() {
            for field in ["activity", "orchestration", "entityName"] {
                if let Some(name) = function.bindings()[0].get(field).and_then(Value::as_str) {
                    functions.insert(name.to_lowercase(), function.name().to_owned());
                }
            }
        }
        Self {
            app,
            functions: Arc::new(functions),
            desk: Arc::default(),
        }
    }

    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap()
    }

    pub fn log(&self) -> Log {
        self.desk().log.clone()
    }

    pub fn show(&self, states: impl IntoIterator<Item = OrchestrationInfo>) {
        let mut desk = self.desk();
        for state in states {
            let queue = desk.prepared.entry(state.id.clone()).or_default();
            queue.push_back(state);
        }
    }

    /// A start or an answer returns after all work that it makes.
    pub fn quick(self) -> Self {
        self.desk().is_quick = true;
        self
    }

    /// The scheduler does not know its runs any more.
    pub fn go_blind(&self) {
        self.desk().is_blind = true;
    }

    /// The scheduler gives no answer any more.
    pub fn go_offline(&self) {
        self.desk().is_offline = true;
    }

    /// Starts a run with this exact input. Nothing else happens before [`Self::work`].
    pub async fn begin(&self, name: &str, id: &str, parent: Option<&str>, input: &Value) {
        let parent = parent.map(|parent| (parent.to_owned(), 0));
        self.open(id, name, "", parent, input.to_string()).await;
    }

    async fn open(
        &self,
        id: &str,
        name: &str,
        version: &str,
        parent: Option<(String, i32)>,
        input: String,
    ) {
        let above = parent.as_ref().map(|(id, _)| id.as_str());
        let start = events::started(name, version, id, above, input);
        let run = Run {
            name: name.to_owned(),
            version: version.to_owned(),
            parent,
            past: Vec::new(),
            phase: RunPhase::Pending,
            status: None,
            output: None,
            failure: None,
        };
        self.desk().runs.insert(id.to_owned(), run);
        self.feed(id, vec![(-1, start)]).await;
    }

    /// Gives events to a run and does its next turn.
    async fn feed(&self, id: &str, events: Vec<(i32, EventType)>) {
        let begin = (
            -1,
            EventType::OrchestratorStarted(OrchestratorStartedEvent::default()),
        );
        let new = std::iter::once(begin).chain(events);
        let new: Vec<HistoryEvent> = new.map(events::past).collect();
        let (past, name) = {
            let desk = self.desk();
            let run = &desk.runs[id];
            if run.phase.is_final() {
                return;
            }
            (run.past.clone(), run.name.clone())
        };
        let response = self.turn(id, &name, past, new.clone()).await;
        assert!(!response.requires_history);
        // The real host ends a run with a larger status as failed.
        let shown = response.custom_status.as_deref().unwrap_or_default();
        assert!(shown.encode_utf16().count() <= 8_192);
        let mut end = None;
        {
            let mut desk = self.desk();
            let status = response.custom_status.map(|text| read(&text));
            if let Some(status) = &status {
                desk.log.statuses.push((id.to_owned(), status.clone()));
            }
            let mut todo = Vec::new();
            let run = desk.runs.get_mut(id).unwrap();
            run.past.extend(new);
            run.phase = RunPhase::Running;
            run.status = status.or(run.status.take());
            for action in response.actions {
                let kind = action.orchestrator_action_type.unwrap();
                if let Some((phase, output, failure)) = events::ended(&kind) {
                    run.phase = phase;
                    run.output = output;
                    run.failure = failure;
                    end = run.parent.clone();
                    continue;
                }
                let (event, wanted) = events::scheduled(action.id, kind);
                run.past.push(events::past((action.id, event)));
                todo.push((id.to_owned(), wanted));
            }
            desk.todo.extend(todo);
        }
        if let Some((parent, task)) = end.filter(|(parent, _)| self.knows(parent)) {
            let event = {
                let desk = self.desk();
                let run = &desk.runs[id];
                events::child_ended(task, run.output.as_ref(), run.failure.as_ref())
            };
            Box::pin(self.feed(&parent, vec![(-1, event)])).await;
        }
    }

    fn knows(&self, id: &str) -> bool {
        self.desk().runs.contains_key(id)
    }

    async fn turn(
        &self,
        id: &str,
        name: &str,
        past: Vec<HistoryEvent>,
        new: Vec<HistoryEvent>,
    ) -> OrchestratorResponse {
        let request = OrchestratorRequest {
            instance_id: id.to_owned(),
            past_events: past,
            new_events: new,
            ..OrchestratorRequest::default()
        };
        let function = &self.functions[&name.to_lowercase()];
        let (status, body) = in_time(self.app.invoke(function, &call(&request))).await;
        assert_eq!(status, 200, "{body}");
        answer(&body)
    }

    /// Reads the whole history of a run again, as after a restart of the program. Gives the actions and the status.
    pub async fn cold(&self, id: &str) -> (usize, Option<Value>) {
        let (past, name) = {
            let desk = self.desk();
            (desk.runs[id].past.clone(), desk.runs[id].name.clone())
        };
        let split = past.len() - 1;
        let (past, new) = past.split_at(split);
        let response = self.turn(id, &name, past.to_vec(), new.to_vec()).await;
        let status = response.custom_status.map(|text| read(&text));
        (response.actions.len(), status)
    }

    /// These events come together, each with the text of its data.
    pub async fn events(&self, id: &str, events: &[(&str, String)]) {
        let events = events.iter();
        let events = events.map(|(name, text)| (-1, events::raised_text(name, text.clone())));
        self.feed(id, events.collect()).await;
    }

    /// Does the waiting step and so many equal ones after it, and goes on only after the last one. The run then reads the whole history
    /// one time, and not again after each step.
    pub async fn repeat(&self, id: &str, times: i32) {
        let Some((
            _,
            Todo::Step {
                task,
                name,
                version,
                input,
            },
        )) = self.desk().todo.pop_front()
        else {
            panic!("a step must wait");
        };
        for number in 0..times {
            let result = self.activity(&name, id, &input).await;
            let ended = (-1, events::step_ended(task + number, result));
            if number + 1 == times {
                self.feed(id, vec![ended]).await;
                return;
            }
            let next = events::step_scheduled(&name, &version, &input);
            let mut desk = self.desk();
            let past = &mut desk.runs.get_mut(id).unwrap().past;
            past.push(events::past(ended));
            past.push(events::past((task + number + 1, next)));
        }
    }

    /// What waits for the host.
    pub fn waiting(&self) -> Vec<Todo> {
        self.desk()
            .todo
            .iter()
            .map(|(_, todo)| todo.clone())
            .collect()
    }

    /// Does the first thing that waits. `false`: there is none.
    pub async fn step(&self) -> bool {
        let next = self.desk().todo.pop_front();
        let Some((id, todo)) = next else {
            return false;
        };
        match todo {
            Todo::Step {
                task, name, input, ..
            } => {
                let result = self.activity(&name, &id, &input).await;
                self.feed(&id, vec![(-1, events::step_ended(task, result))])
                    .await;
            }
            Todo::Child {
                task,
                name,
                version,
                instance,
                input,
            } => {
                let parent = Some((id, task));
                self.open(&instance, &name, &version, parent, input.to_string())
                    .await;
            }
            Todo::Ask {
                call,
                entity,
                input,
            } => {
                let result = self.ask(&entity, &call, &input).await;
                self.feed(&id, vec![(-1, events::answered(&call, result))])
                    .await;
            }
        }
        true
    }

    /// Does all that waits, until each run ended or waits for a person.
    pub async fn work(&self) {
        while self.step().await {}
    }

    /// Runs the code of a step. `None`: it failed.
    pub async fn activity(&self, name: &str, run: &str, input: &Value) -> Option<Value> {
        let seen = (name.to_owned(), input.clone());
        self.desk().log.steps.push(seen);
        let text = json!(input.to_string()).to_string();
        let body =
            json!({"Data": {"input": text}, "Metadata": {"instanceId": json!(run).to_string()}});
        let function = &self.functions[&name.to_lowercase()];
        let (status, body) = in_time(self.app.invoke(function, body.to_string().as_bytes())).await;
        (status == 200).then(|| read(&body)["ReturnValue"].clone())
    }

    async fn ask(&self, entity: &str, id: &str, input: &Value) -> Result<Option<String>, String> {
        let seen = (entity.to_owned(), input.clone());
        let state = {
            let mut desk = self.desk();
            desk.log.asked.push(seen);
            desk.entities.get(entity).cloned()
        };
        let batch = EntityBatchRequest {
            instance_id: entity.to_owned(),
            entity_state: state,
            operations: vec![OperationRequest {
                operation: "run".to_owned(),
                request_id: id.to_owned(),
                input: Some(input.to_string()),
                ..OperationRequest::default()
            }],
            ..EntityBatchRequest::default()
        };
        let name = entity[1..].split('@').next().unwrap();
        let function = &self.functions[&name.to_lowercase()];
        let (status, body) = in_time(self.app.invoke(function, &call(&batch))).await;
        assert_eq!(status, 200);
        let done: EntityBatchResult = answer(&body);
        if let Some(state) = done.entity_state {
            self.desk().entities.insert(entity.to_owned(), state);
        }
        let first = done.results.into_iter().next().unwrap();
        match first.result_type.unwrap() {
            ResultType::Success(done) => Ok(done.result),
            ResultType::Failure(failed) => Err(failed.failure_details.unwrap().error_message),
        }
    }

    /// The state of a run that this host did.
    pub fn state_of(&self, id: &str) -> Option<OrchestrationInfo> {
        let desk = self.desk();
        let run = desk.runs.get(id)?;
        let mut state = state(id, &run.name, run.phase);
        state.version.clone_from(&run.version);
        state.status.clone_from(&run.status);
        state.output.clone_from(&run.output);
        state.failure.clone_from(&run.failure);
        state.parent = run.parent.as_ref().map(|(id, _)| id.clone());
        Some(state)
    }

    /// The outputs of a run that ended well, without their types.
    pub fn outputs(&self, id: &str) -> Vec<Value> {
        let state = self.state_of(id).unwrap();
        assert_eq!(state.phase, RunPhase::Completed, "{:?}", state.failure);
        let output = state.output.unwrap();
        let output = output.as_array().unwrap().iter();
        output.map(|one| one["value"].clone()).collect()
    }

    /// Why a run failed.
    pub fn failure(&self, id: &str) -> String {
        let state = self.state_of(id).unwrap();
        assert_eq!(state.phase, RunPhase::Failed);
        state.failure.unwrap().message
    }
}

pub fn read(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

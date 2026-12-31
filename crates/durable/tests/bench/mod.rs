//! A scheduler that a test drives by hand: a step runs when the test wants it, and the test sees each action.
#![allow(dead_code, reason = "each test program uses a part of it")]

mod board;
mod family;
mod parts;
mod shop;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use agent_framework_durable::durabletask::wire::history_event::EventType;
use agent_framework_durable::durabletask::wire::operation_result::ResultType;
use agent_framework_durable::durabletask::wire::orchestrator_action::OrchestratorActionType as Action;
use agent_framework_durable::durabletask::wire::send_entity_message_action::EntityMessageType;
use agent_framework_durable::durabletask::wire::{
    CompleteOrchestrationAction, EntityBatchRequest, EntityOperationCalledEvent,
    EntityOperationCompletedEvent, EntityOperationFailedEvent, EventRaisedEvent,
    ExecutionStartedEvent, HistoryEvent, OperationRequest, OrchestrationInstance,
    OrchestrationStatus, OrchestratorRequest, OrchestratorResponse, OrchestratorStartedEvent,
    ParentInstanceInfo, SubOrchestrationInstanceCompletedEvent,
    SubOrchestrationInstanceCreatedEvent, SubOrchestrationInstanceFailedEvent, TaskCompletedEvent,
    TaskFailedEvent, TaskFailureDetails, TaskScheduledEvent,
};
use agent_framework_durable::worker::Fault;
use agent_framework_durable::{DurableWorkflow, Runner, Tasks};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{DataValue, Workflow};
use serde_json::{Value, json};

pub use board::*;
#[allow(unused_imports, reason = "each test program uses a part of it")]
pub use family::Family;
pub use parts::*;
#[allow(unused_imports, reason = "each test program uses a part of it")]
pub use shop::Shop;

/// An action that the scheduler must do now.
#[derive(Debug, Clone, PartialEq)]
pub enum Todo {
    Activity {
        id: i32,
        name: String,
        input: Value,
    },
    Child {
        id: i32,
        name: String,
        instance: String,
        input: Value,
    },
    Agent {
        call: String,
        entity: String,
        input: Value,
    },
}

impl Todo {
    /// The end of the name after the name of the workflow.
    pub fn name(&self) -> &str {
        match self {
            Self::Activity { name, .. } | Self::Child { name, .. } => name,
            Self::Agent { entity, .. } => entity,
        }
    }

    pub fn input(&self) -> &Value {
        match self {
            Self::Activity { input, .. }
            | Self::Child { input, .. }
            | Self::Agent { input, .. } => input,
        }
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq)]
pub enum End {
    Completed(Value),
    Failed(String),
    Terminated,
}

/// The result of one turn of a run.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub todo: Vec<Todo>,
    pub status: Value,
    pub end: Option<End>,
}

impl Turn {
    pub fn names(&self) -> Vec<&str> {
        self.todo.iter().map(Todo::name).collect()
    }

    /// The only action of the turn.
    pub fn only(&self) -> &Todo {
        let [todo] = &*self.todo else {
            panic!(
                "one action, and not {:?} with the end {:?}",
                self.todo, self.end
            );
        };
        todo
    }

    /// The names of the events in the status, with their executors.
    pub fn events(&self) -> Vec<(String, String)> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let events = self.status["events"].as_array().into_iter().flatten();
        let events = events.map(|shown| &shown["event"]);
        events
            .map(|event| (text(&event["type"]), text(&event["executor_id"])))
            .collect()
    }

    /// The ids of the open requests.
    pub fn requests(&self) -> Vec<&str> {
        let requests = self.status["pending_requests"]
            .as_array()
            .into_iter()
            .flatten();
        requests
            .filter_map(|request| request["request_id"].as_str())
            .collect()
    }

    /// The outputs of a run that ended well.
    pub fn outputs(&self) -> Vec<DataValue> {
        let Some(End::Completed(outputs)) = &self.end else {
            panic!("the run must complete: {self:?}");
        };
        serde_json::from_value(outputs.clone()).unwrap()
    }

    pub fn texts(&self) -> Vec<String> {
        let outputs = self.outputs().into_iter();
        outputs.map(|output| output.get().unwrap()).collect()
    }

    pub fn failure(&self) -> &str {
        let Some(End::Failed(text)) = &self.end else {
            panic!("the run must fail: {self:?}");
        };
        text
    }
}

pub struct Bench {
    runner: Runner,
    past: BTreeMap<String, Vec<HistoryEvent>>,
    entities: HashMap<String, String>,
    /// The names of the activities that ran.
    pub steps: Vec<String>,
    /// Each request to an agent, with its entity.
    pub asked: Vec<(String, Value)>,
}

impl Bench {
    pub fn new(make: impl Fn() -> Workflow + Send + Sync + 'static) -> Self {
        let mut tasks = Tasks::new();
        let workflow = DurableWorkflow::new(move || Ok(make())).unwrap();
        workflow.register(&mut tasks).unwrap();
        Self::of(tasks)
    }

    pub fn of(tasks: Tasks) -> Self {
        Self {
            runner: Runner::new(Arc::new(tasks)),
            past: BTreeMap::new(),
            entities: HashMap::new(),
            steps: Vec::new(),
            asked: Vec::new(),
        }
    }

    /// Starts a run as a client does.
    pub async fn start(&mut self, workflow: &str, instance: &str, input: Value) -> Turn {
        let input = json!({ "_durable_workflow_version": 2, "input": input });
        self.start_as(&format!("dafx-{workflow}"), instance, None, &input)
            .await
    }

    /// Starts a run with this exact input.
    pub async fn start_as(
        &mut self,
        name: &str,
        instance: &str,
        parent: Option<&str>,
        input: &Value,
    ) -> Turn {
        let of = |id: &str| OrchestrationInstance {
            instance_id: id.to_owned(),
            ..OrchestrationInstance::default()
        };
        let start = EventType::ExecutionStarted(ExecutionStartedEvent {
            name: name.to_owned(),
            input: Some(input.to_string()),
            orchestration_instance: Some(of(instance)),
            parent_instance: parent.map(|parent| ParentInstanceInfo {
                orchestration_instance: Some(of(parent)),
                ..ParentInstanceInfo::default()
            }),
            ..ExecutionStartedEvent::default()
        });
        self.past.remove(instance);
        self.feed(instance, vec![start]).await
    }

    /// Gives new events to a run.
    pub async fn feed(&mut self, instance: &str, events: Vec<EventType>) -> Turn {
        let turn = EventType::OrchestratorStarted(OrchestratorStartedEvent::default());
        let events = std::iter::once(turn).chain(events);
        let new: Vec<HistoryEvent> = events.map(|event| past_event(-1, event)).collect();
        let past = self.past.get(instance).cloned().unwrap_or_default();
        let answer = self.turn(instance, past, new.clone()).await.unwrap();
        let known = self.past.entry(instance.to_owned()).or_default();
        known.extend(new);
        for action in &answer.actions {
            let kind = action.orchestrator_action_type.clone().unwrap();
            if let Some(event) = scheduled(kind) {
                known.push(past_event(action.id, event));
            }
        }
        read(answer)
    }

    async fn turn(
        &self,
        instance: &str,
        past: Vec<HistoryEvent>,
        new: Vec<HistoryEvent>,
    ) -> Result<OrchestratorResponse, Fault> {
        let request = OrchestratorRequest {
            instance_id: instance.to_owned(),
            past_events: past,
            new_events: new,
            ..OrchestratorRequest::default()
        };
        in_time(self.runner.orchestration(request)).await
    }

    /// Reads the whole history again, as a worker does after a restart.
    pub async fn cold(&self, instance: &str) -> Turn {
        let past = self.past[instance].clone();
        read(self.turn(instance, past, Vec::new()).await.unwrap())
    }

    /// Checks that a worker after a restart shows the same and does nothing twice.
    pub async fn same_after_restart(&self, instance: &str, turn: &Turn) {
        for _ in 0..2 {
            let cold = self.cold(instance).await;
            assert_eq!(cold.status, turn.status);
            assert_eq!(cold.end, turn.end);
            assert!(cold.todo.is_empty(), "{:?}", cold.todo);
        }
    }

    /// Changes the history, as an older or a wrong program would have written it.
    pub async fn with_history(
        &self,
        instance: &str,
        change: impl FnOnce(&mut Vec<HistoryEvent>),
    ) -> Result<Turn, Fault> {
        let mut past = self.past[instance].clone();
        change(&mut past);
        self.turn(instance, past, Vec::new()).await.map(read)
    }

    /// Runs the code of an activity with any input.
    pub async fn activity(&self, name: &str, input: Value) -> Result<Value, Fault> {
        in_time(self.runner.activity(name, "root", input)).await
    }

    /// Does an action, and gives the event with its result. The run does not know it yet.
    pub async fn perform(&mut self, instance: &str, todo: &Todo) -> EventType {
        match todo {
            Todo::Activity { id, name, input } => {
                self.steps.push(name.clone());
                let done = self.runner.activity(name, instance, input.clone());
                match in_time(done).await {
                    Ok(result) => completed(*id, &result),
                    Err(Fault::Failed(error)) => failed(*id, &error.to_string()),
                    Err(Fault::Redeliver) => panic!("nobody stopped the worker"),
                }
            }
            Todo::Agent {
                call,
                entity,
                input,
            } => self.ask(call, entity, input).await,
            Todo::Child {
                id,
                name,
                instance: child,
                input,
            } => {
                let turn = Box::pin(self.start_as(name, child, Some(instance), input)).await;
                let turn = Box::pin(self.go_on(child, turn)).await;
                child_ended(*id, &turn)
            }
        }
    }

    async fn ask(&mut self, call: &str, entity: &str, input: &Value) -> EventType {
        self.asked.push((entity.to_owned(), input.clone()));
        let batch = EntityBatchRequest {
            instance_id: entity.to_owned(),
            entity_state: self.entities.get(entity).cloned(),
            operations: vec![OperationRequest {
                operation: "run".to_owned(),
                request_id: call.to_owned(),
                input: Some(input.to_string()),
                ..OperationRequest::default()
            }],
            ..EntityBatchRequest::default()
        };
        let done = in_time(self.runner.entity(batch)).await.unwrap();
        if let Some(state) = done.entity_state {
            self.entities.insert(entity.to_owned(), state);
        }
        match done
            .results
            .into_iter()
            .next()
            .unwrap()
            .result_type
            .unwrap()
        {
            ResultType::Success(done) => answered(call, done.result),
            ResultType::Failure(failure) => {
                EventType::EntityOperationFailed(EntityOperationFailedEvent {
                    request_id: call.to_owned(),
                    failure_details: failure.failure_details,
                })
            }
        }
    }

    /// Does all actions, one after the other, until the run ends or waits for something outside.
    pub async fn go_on(&mut self, instance: &str, mut turn: Turn) -> Turn {
        while !turn.todo.is_empty() {
            let mut results = Vec::new();
            for todo in &turn.todo {
                results.push(self.perform(instance, todo).await);
            }
            turn = self.feed(instance, results).await;
        }
        turn
    }

    /// Does the actions, and gives the results back in the other order.
    pub async fn go_on_backwards(&mut self, instance: &str, mut turn: Turn) -> Turn {
        while !turn.todo.is_empty() {
            let mut results = Vec::new();
            for todo in &turn.todo {
                results.push(self.perform(instance, todo).await);
            }
            results.reverse();
            turn = self.feed(instance, results).await;
        }
        turn
    }

    /// Starts a run and goes on to its end or to its first wait.
    pub async fn run(&mut self, workflow: &str, instance: &str, input: Value) -> Turn {
        let turn = self.start(workflow, instance, input).await;
        self.go_on(instance, turn).await
    }

    /// Does one action, and gives its result to the run.
    pub async fn step(&mut self, instance: &str, todo: &Todo) -> Turn {
        let result = self.perform(instance, todo).await;
        self.feed(instance, vec![result]).await
    }

    /// Sends the answer to a request.
    pub async fn answer(&mut self, instance: &str, request: &str, answer: Value) -> Turn {
        self.feed(instance, vec![raised(request, &answer)]).await
    }
}

fn past_event(id: i32, event: EventType) -> HistoryEvent {
    HistoryEvent {
        event_id: id,
        event_type: Some(event),
        ..HistoryEvent::default()
    }
}

/// What the scheduler writes into the history for an action.
fn scheduled(action: Action) -> Option<EventType> {
    Some(match action {
        Action::ScheduleTask(task) => EventType::TaskScheduled(TaskScheduledEvent {
            name: task.name,
            version: task.version,
            input: task.input,
            ..TaskScheduledEvent::default()
        }),
        Action::CreateSubOrchestration(child) => {
            EventType::SubOrchestrationInstanceCreated(SubOrchestrationInstanceCreatedEvent {
                instance_id: child.instance_id,
                name: child.name,
                version: child.version,
                input: child.input,
                ..SubOrchestrationInstanceCreatedEvent::default()
            })
        }
        Action::SendEntityMessage(message) => match message.entity_message_type? {
            EntityMessageType::EntityOperationCalled(call) => {
                EventType::EntityOperationCalled(EntityOperationCalledEvent {
                    parent_instance_id: None,
                    parent_execution_id: None,
                    ..call
                })
            }
            other => panic!("a workflow only calls: {other:?}"),
        },
        Action::CompleteOrchestration(_) => return None,
        other => panic!("a workflow does not do this: {other:?}"),
    })
}

fn json_of(text: Option<String>) -> Value {
    text.map_or(Value::Null, |text| serde_json::from_str(&text).unwrap())
}

fn read(answer: OrchestratorResponse) -> Turn {
    let mut turn = Turn {
        todo: Vec::new(),
        status: json_of(answer.custom_status),
        end: None,
    };
    for action in answer.actions {
        let id = action.id;
        match action.orchestrator_action_type.unwrap() {
            Action::ScheduleTask(task) => turn.todo.push(Todo::Activity {
                id,
                name: task.name,
                input: json_of(task.input),
            }),
            Action::CreateSubOrchestration(child) => turn.todo.push(Todo::Child {
                id,
                name: child.name,
                instance: child.instance_id,
                input: json_of(child.input),
            }),
            Action::SendEntityMessage(message) => match message.entity_message_type.unwrap() {
                EntityMessageType::EntityOperationCalled(call) => {
                    assert_eq!(call.operation, "run");
                    turn.todo.push(Todo::Agent {
                        call: call.request_id,
                        entity: call.target_instance_id.unwrap(),
                        input: json_of(call.input),
                    });
                }
                other => panic!("a workflow only calls: {other:?}"),
            },
            Action::CompleteOrchestration(end) => turn.end = Some(ended(end)),
            other => panic!("a workflow does not do this: {other:?}"),
        }
    }
    turn
}

fn ended(end: CompleteOrchestrationAction) -> End {
    match OrchestrationStatus::try_from(end.orchestration_status).unwrap() {
        OrchestrationStatus::Completed => End::Completed(json_of(end.result)),
        OrchestrationStatus::Terminated => End::Terminated,
        _ => End::Failed(end.failure_details.unwrap_or_default().error_message),
    }
}

pub fn completed(id: i32, result: &Value) -> EventType {
    EventType::TaskCompleted(TaskCompletedEvent {
        task_scheduled_id: id,
        result: Some(result.to_string()),
    })
}

fn details(text: &str) -> Option<TaskFailureDetails> {
    Some(TaskFailureDetails {
        error_type: "Test".to_owned(),
        error_message: text.to_owned(),
        ..TaskFailureDetails::default()
    })
}

pub fn failed(id: i32, text: &str) -> EventType {
    EventType::TaskFailed(TaskFailedEvent {
        task_scheduled_id: id,
        failure_details: details(text),
    })
}

pub fn answered(call: &str, answer: Option<String>) -> EventType {
    EventType::EntityOperationCompleted(EntityOperationCompletedEvent {
        request_id: call.to_owned(),
        output: answer,
    })
}

pub fn raised(name: &str, input: &Value) -> EventType {
    EventType::EventRaised(EventRaisedEvent {
        name: name.to_owned(),
        input: Some(input.to_string()),
    })
}

pub fn child_completed(id: i32, result: &Value) -> EventType {
    EventType::SubOrchestrationInstanceCompleted(SubOrchestrationInstanceCompletedEvent {
        task_scheduled_id: id,
        result: Some(result.to_string()),
    })
}

/// The event for the outer run when an inner one ended.
pub fn child_ended(id: i32, turn: &Turn) -> EventType {
    match &turn.end {
        Some(End::Completed(result)) => child_completed(id, result),
        Some(End::Failed(text)) => {
            EventType::SubOrchestrationInstanceFailed(SubOrchestrationInstanceFailedEvent {
                task_scheduled_id: id,
                failure_details: details(text),
            })
        }
        other => panic!("the inner run must end: {other:?} {:?}", turn.status),
    }
}

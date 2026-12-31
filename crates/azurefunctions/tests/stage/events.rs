//! The history of a run in a test, in the form of a real host.

use agent_framework_durable::backend::{RunFailure, RunPhase};
use agent_framework_durable::durabletask::wire::history_event::EventType;
use agent_framework_durable::durabletask::wire::orchestrator_action::OrchestratorActionType as Action;
use agent_framework_durable::durabletask::wire::send_entity_message_action::EntityMessageType;
use agent_framework_durable::durabletask::wire::{
    EventRaisedEvent, EventSentEvent, ExecutionStartedEvent, HistoryEvent, OrchestrationInstance,
    OrchestrationStatus, ParentInstanceInfo, SubOrchestrationInstanceCompletedEvent,
    SubOrchestrationInstanceCreatedEvent, SubOrchestrationInstanceFailedEvent, TaskCompletedEvent,
    TaskFailedEvent, TaskFailureDetails, TaskScheduledEvent,
};
use serde_json::{Value, json};

use super::read;

/// What a run wants from the host.
#[derive(Debug, Clone, PartialEq)]
pub enum Todo {
    Step {
        task: i32,
        name: String,
        version: String,
        input: Value,
    },
    Child {
        task: i32,
        name: String,
        version: String,
        instance: String,
        input: Value,
    },
    Ask {
        call: String,
        entity: String,
        input: Value,
    },
}

impl Todo {
    pub fn name(&self) -> &str {
        match self {
            Self::Step { name, .. } | Self::Child { name, .. } => name,
            Self::Ask { entity, .. } => entity,
        }
    }

    pub fn input(&self) -> &Value {
        match self {
            Self::Step { input, .. } | Self::Child { input, .. } | Self::Ask { input, .. } => input,
        }
    }
}

pub(super) fn past((id, event): (i32, EventType)) -> HistoryEvent {
    HistoryEvent {
        event_id: id,
        event_type: Some(event),
        ..HistoryEvent::default()
    }
}

pub(super) fn started(
    name: &str,
    version: &str,
    id: &str,
    parent: Option<&str>,
    input: String,
) -> EventType {
    let of = |id: &str| OrchestrationInstance {
        instance_id: id.to_owned(),
        ..OrchestrationInstance::default()
    };
    EventType::ExecutionStarted(ExecutionStartedEvent {
        name: name.to_owned(),
        version: (!version.is_empty()).then(|| version.to_owned()),
        input: Some(input),
        orchestration_instance: Some(of(id)),
        parent_instance: parent.map(|parent| ParentInstanceInfo {
            orchestration_instance: Some(of(parent)),
            ..ParentInstanceInfo::default()
        }),
        ..ExecutionStartedEvent::default()
    })
}

fn json_of(text: Option<String>) -> Value {
    text.map_or(Value::Null, |text| read(&text))
}

/// What the host writes for an action, and what it must do.
pub(super) fn scheduled(id: i32, action: Action) -> (EventType, Todo) {
    match action {
        Action::ScheduleTask(task) => {
            let todo = Todo::Step {
                task: id,
                name: task.name.clone(),
                version: task.version.clone().unwrap_or_default(),
                input: json_of(task.input.clone()),
            };
            let event = TaskScheduledEvent {
                name: task.name,
                version: task.version,
                input: task.input,
                ..TaskScheduledEvent::default()
            };
            (EventType::TaskScheduled(event), todo)
        }
        Action::CreateSubOrchestration(child) => {
            let todo = Todo::Child {
                task: id,
                name: child.name.clone(),
                version: child.version.clone().unwrap_or_default(),
                instance: child.instance_id.clone(),
                input: json_of(child.input.clone()),
            };
            let event = SubOrchestrationInstanceCreatedEvent {
                instance_id: child.instance_id,
                name: child.name,
                version: child.version,
                input: child.input,
                ..SubOrchestrationInstanceCreatedEvent::default()
            };
            (EventType::SubOrchestrationInstanceCreated(event), todo)
        }
        Action::SendEntityMessage(message) => match message.entity_message_type.unwrap() {
            EntityMessageType::EntityOperationCalled(call) => {
                assert_eq!(call.operation, "run");
                let entity = call.target_instance_id.unwrap();
                // The host writes the messages in the older form, see `tests/own/recorded`.
                let sent =
                    json!({"op": call.operation, "input": call.input, "id": call.request_id});
                let event = EventSentEvent {
                    instance_id: entity.clone(),
                    name: "op".to_owned(),
                    input: Some(sent.to_string()),
                };
                let todo = Todo::Ask {
                    call: call.request_id,
                    entity,
                    input: json_of(call.input),
                };
                (EventType::EventSent(event), todo)
            }
            other => panic!("a workflow only calls: {other:?}"),
        },
        other => panic!("a workflow does not do this: {other:?}"),
    }
}

/// How the run ended, when this action is its end.
pub(super) fn ended(action: &Action) -> Option<(RunPhase, Option<Value>, Option<RunFailure>)> {
    let Action::CompleteOrchestration(end) = action else {
        return None;
    };
    let output = end.result.as_deref().map(read);
    let failure = end.failure_details.as_ref().map(|failure| RunFailure {
        kind: failure.error_type.clone(),
        message: failure.error_message.clone(),
    });
    let phase = match OrchestrationStatus::try_from(end.orchestration_status).unwrap() {
        OrchestrationStatus::Completed => RunPhase::Completed,
        OrchestrationStatus::Failed => RunPhase::Failed,
        other => panic!("a workflow does not end like this: {other:?}"),
    };
    Some((phase, output, failure))
}

fn details(text: &str) -> TaskFailureDetails {
    TaskFailureDetails {
        error_type: "Test".to_owned(),
        error_message: text.to_owned(),
        ..TaskFailureDetails::default()
    }
}

/// `None`: the function failed. The real host knows no reason, too.
pub(super) fn step_ended(task: i32, result: Option<Value>) -> EventType {
    match result {
        Some(result) => EventType::TaskCompleted(TaskCompletedEvent {
            task_scheduled_id: task,
            result: Some(result.to_string()),
        }),
        None => EventType::TaskFailed(TaskFailedEvent {
            task_scheduled_id: task,
            failure_details: Some(details("The function failed.")),
        }),
    }
}

pub(super) fn child_ended(
    task: i32,
    output: Option<&Value>,
    failure: Option<&RunFailure>,
) -> EventType {
    match failure {
        Some(failure) => {
            EventType::SubOrchestrationInstanceFailed(SubOrchestrationInstanceFailedEvent {
                task_scheduled_id: task,
                failure_details: Some(details(&failure.message)),
            })
        }
        None => {
            EventType::SubOrchestrationInstanceCompleted(SubOrchestrationInstanceCompletedEvent {
                task_scheduled_id: task,
                result: output.map(Value::to_string),
            })
        }
    }
}

pub(super) fn answered(call: &str, result: Result<Option<String>, String>) -> EventType {
    let result = match result {
        Ok(result) => json!({"result": result}),
        Err(text) => json!({"exceptionType": "Test", "result": text}),
    };
    raised(call, &result)
}

pub(super) fn raised(name: &str, input: &Value) -> EventType {
    raised_text(name, input.to_string())
}

pub(super) fn raised_text(name: &str, text: String) -> EventType {
    EventType::EventRaised(EventRaisedEvent {
        name: name.to_owned(),
        input: Some(text),
    })
}

pub(super) fn step_scheduled(name: &str, version: &str, input: &Value) -> EventType {
    EventType::TaskScheduled(TaskScheduledEvent {
        name: name.to_owned(),
        version: (!version.is_empty()).then(|| version.to_owned()),
        input: Some(input.to_string()),
        ..TaskScheduledEvent::default()
    })
}

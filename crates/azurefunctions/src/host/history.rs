//! The messages between an orchestration and entities, in the history that the host sends.
//!
//! The scheduler has an own event for each kind of message. The durable extension writes all of them in an older form: `EventSent` and
//! `EventRaised` with JSON inside. The code that runs an orchestration again knows only the first form, so it would never see an answer.

use std::collections::HashMap;

use agent_framework_core::types::JsonMap;
use agent_framework_durable::durabletask::wire::history_event::EventType;
use agent_framework_durable::durabletask::wire::{
    EntityLockGrantedEvent, EntityLockRequestedEvent, EntityOperationCalledEvent,
    EntityOperationCompletedEvent, EntityOperationFailedEvent, EntityOperationSignaledEvent,
    EntityUnlockSentEvent, EventRaisedEvent, EventSentEvent, OrchestratorRequest,
    TaskFailureDetails,
};
use serde::Deserialize;
use serde_json::Value;

use super::unmark;

/// Writes the messages of the history in the form of the scheduler, and the steps as the code wanted them.
pub(crate) fn restore(request: &mut OrchestratorRequest) {
    let mut open = HashMap::new();
    let events = request
        .past_events
        .iter_mut()
        .chain(&mut request.new_events);
    for event in events {
        event.event_type = event.event_type.take().map(|kind| match kind {
            EventType::EventSent(sent) => of_sent(sent, &mut open),
            EventType::EventRaised(raised) => of_raised(raised, &mut open),
            EventType::TaskScheduled(mut step) => {
                step.input = step.input.and_then(|input| unmark(input).input);
                EventType::TaskScheduled(step)
            }
            other => other,
        });
    }
}

/// What the orchestration waits for, by the id of its message.
enum Waits {
    ForResult,
    ForLock,
}

/// A message to an entity.
#[derive(Deserialize)]
struct Sent {
    id: String,
    #[serde(default)]
    op: Option<String>,
    #[serde(default)]
    signal: bool,
    #[serde(default)]
    input: Option<String>,
    /// The time of a later message.
    #[serde(default)]
    due: Option<String>,
    /// The entities that the orchestration wants for itself.
    #[serde(default)]
    lockset: Option<Vec<Entity>>,
    #[serde(default)]
    pos: i32,
}

#[derive(Deserialize)]
struct Entity {
    name: String,
    key: String,
}

fn of_sent(event: EventSentEvent, open: &mut HashMap<String, Waits>) -> EventType {
    // An event for another orchestration can have each name and each text.
    let is_for_entity = event.instance_id.starts_with('@');
    let sent = event.input.as_deref().filter(|_| is_for_entity);
    let Some(sent) = sent.and_then(|text| serde_json::from_str::<Sent>(text).ok()) else {
        return EventType::EventSent(event);
    };
    let target = Some(event.instance_id.clone());
    if event.name == "release" {
        return EventType::EntityUnlockSent(EntityUnlockSentEvent {
            critical_section_id: sent.id,
            target_instance_id: target,
            ..EntityUnlockSentEvent::default()
        });
    }
    // `op`, or `op@` and a time.
    if event.name != "op" && !event.name.starts_with("op@") {
        return EventType::EventSent(event);
    }
    if let Some(entities) = sent.lockset {
        open.insert(sent.id.clone(), Waits::ForLock);
        let ids = entities.iter();
        return EventType::EntityLockRequested(EntityLockRequestedEvent {
            critical_section_id: sent.id,
            lock_set: ids
                .map(|one| format!("@{}@{}", one.name, one.key))
                .collect(),
            position: sent.pos,
            ..EntityLockRequestedEvent::default()
        });
    }
    let operation = sent.op.unwrap_or_default();
    let scheduled_time = sent.due.and_then(|time| time.parse().ok());
    if sent.signal {
        return EventType::EntityOperationSignaled(EntityOperationSignaledEvent {
            request_id: sent.id,
            operation,
            scheduled_time,
            input: sent.input,
            target_instance_id: target,
            ..EntityOperationSignaledEvent::default()
        });
    }
    open.insert(sent.id.clone(), Waits::ForResult);
    EventType::EntityOperationCalled(EntityOperationCalledEvent {
        request_id: sent.id,
        operation,
        scheduled_time,
        input: sent.input,
        target_instance_id: target,
        ..EntityOperationCalledEvent::default()
    })
}

/// The answer of an entity has the id of the message as its name. Each other name is an event of the program.
fn of_raised(event: EventRaisedEvent, open: &mut HashMap<String, Waits>) -> EventType {
    let request_id = event.name.clone();
    match open.remove(&request_id) {
        None => EventType::EventRaised(event),
        Some(Waits::ForLock) => EventType::EntityLockGranted(EntityLockGrantedEvent {
            critical_section_id: request_id,
        }),
        Some(Waits::ForResult) => match result_of(event.input.as_deref()) {
            Ok(output) => EventType::EntityOperationCompleted(EntityOperationCompletedEvent {
                request_id,
                output,
            }),
            Err(failure) => EventType::EntityOperationFailed(EntityOperationFailedEvent {
                request_id,
                failure_details: Some(*failure),
            }),
        },
    }
}

/// The JSON text of the result, or why the operation failed.
fn result_of(answer: Option<&str>) -> Result<Option<String>, Box<TaskFailureDetails>> {
    let Some(answer) = answer else {
        return Ok(None);
    };
    // Without an end the orchestration would wait for ever.
    let mut answer: JsonMap = serde_json::from_str(answer)
        .map_err(|_| failure("InvalidAnswer", "The answer of the entity cannot be read."))?;
    if let Some(Value::Object(details)) = answer.get("failureDetails") {
        return Err(failure_of(details));
    }
    let result = answer.remove("result").filter(|result| !result.is_null());
    let result = result.map(|result| match result {
        Value::String(text) => text,
        other => other.to_string(),
    });
    // Older versions of the extension have only the type here, and the text as the result.
    let kind = answer.get("exceptionType").filter(|kind| !kind.is_null());
    let Some(kind) = kind else {
        return Ok(result);
    };
    let text = result.unwrap_or_default();
    let text = serde_json::from_str(&text).unwrap_or(text);
    Err(failure(kind.as_str().unwrap_or_default(), &text))
}

fn failure(kind: &str, message: &str) -> Box<TaskFailureDetails> {
    Box::new(TaskFailureDetails {
        error_type: kind.to_owned(),
        error_message: message.to_owned(),
        ..TaskFailureDetails::default()
    })
}

fn failure_of(details: &JsonMap) -> Box<TaskFailureDetails> {
    let text = |name: &str| details.get(name).and_then(Value::as_str);
    let inner = details.get("InnerFailure").and_then(Value::as_object);
    let is_final = details.get("IsNonRetriable").and_then(Value::as_bool);
    Box::new(TaskFailureDetails {
        stack_trace: text("StackTrace").map(str::to_owned),
        inner_failure: inner.map(failure_of),
        is_non_retriable: is_final.unwrap_or_default(),
        ..*failure(
            text("ErrorType").unwrap_or_default(),
            text("ErrorMessage").unwrap_or_default(),
        )
    })
}

#[cfg(test)]
mod tests;

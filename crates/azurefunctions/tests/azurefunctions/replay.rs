//! An orchestration in a test: the host keeps its history and sends all of it each time.

use agent_framework_azurefunctions::AppHandler;
use agent_framework_durable::durabletask::wire::history_event::EventType;
use agent_framework_durable::durabletask::wire::orchestrator_action::OrchestratorActionType;
use agent_framework_durable::durabletask::wire::send_entity_message_action::EntityMessageType;
use agent_framework_durable::durabletask::wire::{
    EntityOperationCalledEvent, EventRaisedEvent, EventSentEvent, ExecutionStartedEvent,
    HistoryEvent, OrchestrationInstance, OrchestratorEntityParameters, OrchestratorRequest,
    OrchestratorResponse, OrchestratorStartedEvent,
};
use prost_types::{Duration, Timestamp};
use serde_json::{Value, json};

use crate::host::{answer, call};

const ID: &str = "root";

pub struct Replay {
    app: AppHandler,
    name: &'static str,
    past: Vec<HistoryEvent>,
    seconds: i64,
}

impl Replay {
    pub fn new(app: AppHandler, name: &'static str) -> Self {
        Self {
            app,
            name,
            past: Vec::new(),
            seconds: 1_800_000_000,
        }
    }

    pub async fn start(&mut self, input: &Value) -> OrchestratorResponse {
        let started = ExecutionStartedEvent {
            name: self.name.to_owned(),
            input: Some(input.to_string()),
            orchestration_instance: Some(OrchestrationInstance {
                instance_id: ID.to_owned(),
                ..OrchestrationInstance::default()
            }),
            ..ExecutionStartedEvent::default()
        };
        self.go_on(vec![(-1, EventType::ExecutionStarted(started))])
            .await
    }

    /// The entity that the orchestration asked gave this result.
    pub async fn completed(
        &mut self,
        id: i32,
        asked: EntityOperationCalledEvent,
        result: &Value,
    ) -> OrchestratorResponse {
        // The host writes the messages in the older form, see `tests/own/recorded`.
        let message = json!({"op": asked.operation, "input": asked.input, "id": asked.request_id});
        let sent = EventSentEvent {
            instance_id: asked.target_instance_id.unwrap(),
            name: "op".to_owned(),
            input: Some(message.to_string()),
        };
        let raised = EventRaisedEvent {
            name: asked.request_id,
            input: Some(json!({"result": result.to_string()}).to_string()),
        };
        self.go_on(vec![
            (id, EventType::EventSent(sent)),
            (-1, EventType::EventRaised(raised)),
        ])
        .await
    }

    /// The same history once more, as after a restart of the program.
    pub async fn again(&self) -> OrchestratorResponse {
        let split = self.past.len() - 1;
        self.send(&self.past[..split], &self.past[split..]).await
    }

    async fn go_on(&mut self, events: Vec<(i32, EventType)>) -> OrchestratorResponse {
        self.seconds += 1;
        let time = Timestamp {
            seconds: self.seconds,
            nanos: 0,
        };
        let begin = EventType::OrchestratorStarted(OrchestratorStartedEvent {});
        let events = [(-1, begin)].into_iter().chain(events);
        let new: Vec<_> = events
            .map(|(event_id, kind)| HistoryEvent {
                event_id,
                timestamp: Some(time),
                event_type: Some(kind),
            })
            .collect();
        let response = self.send(&self.past, &new).await;
        self.past.extend(new);
        response
    }

    async fn send(&self, past: &[HistoryEvent], new: &[HistoryEvent]) -> OrchestratorResponse {
        let request = OrchestratorRequest {
            instance_id: ID.to_owned(),
            past_events: past.to_vec(),
            new_events: new.to_vec(),
            // The real host sends this: the scheduler itself keeps the order of the messages.
            entity_parameters: Some(OrchestratorEntityParameters {
                entity_message_reorder_window: Some(Duration::default()),
            }),
            ..OrchestratorRequest::default()
        };
        let (status, body) = self.app.invoke(self.name, &call(&request)).await;
        assert_eq!(status, 200);
        answer(&body)
    }
}

/// The only action: a call of an entity.
pub fn asked(response: &OrchestratorResponse) -> (i32, EntityOperationCalledEvent) {
    let [action] = response.actions.as_slice() else {
        panic!("one action, not {}", response.actions.len());
    };
    match action.orchestrator_action_type.clone() {
        Some(OrchestratorActionType::SendEntityMessage(message)) => {
            match message.entity_message_type {
                Some(EntityMessageType::EntityOperationCalled(asked)) => (action.id, asked),
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    }
}

/// The result of the orchestration, or the text of its error.
pub fn end(response: &OrchestratorResponse) -> Result<Value, String> {
    let [action] = response.actions.as_slice() else {
        panic!("one action, not {}", response.actions.len());
    };
    match action.orchestrator_action_type.clone() {
        Some(OrchestratorActionType::CompleteOrchestration(end)) => match end.failure_details {
            Some(failure) => Err(failure.error_message),
            None => Ok(serde_json::from_str(&end.result.unwrap_or_default()).unwrap()),
        },
        other => panic!("{other:?}"),
    }
}

//! The Durable Task Scheduler.

use std::fmt;
use std::time::SystemTime;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use durabletask::scheduled_models::ScheduleTime;
use durabletask::wire::{OrchestrationState, OrchestrationStatus};
use durabletask::{Client, EntityId, SignalEntityOptions, reuse_policy, start_request};
use serde_json::Value;

use super::{Backend, EntitySignal, OrchestrationInfo, RunFailure, RunPhase, RunStart, fault};

/// The Durable Task Scheduler or its emulator. A clone uses the same connection.
#[derive(Clone)]
pub struct Scheduler(Client);

impl Scheduler {
    /// Uses a connection of the program.
    #[must_use]
    pub const fn new(client: Client) -> Self {
        Self(client)
    }

    /// Connects to an emulator on this machine, without encryption.
    ///
    /// # Errors
    /// The emulator does not answer, or the name of the hub is empty.
    pub async fn emulator(port: u16, hub: &str) -> Result<Self> {
        let client = Client::emulator(port, hub).await;
        client
            .map(Self)
            .map_err(|error| fault("connect to the emulator", &error))
    }

    /// The client of the SDK, for what this crate does not have.
    #[must_use]
    pub const fn client(&self) -> &Client {
        &self.0
    }
}

impl fmt::Debug for Scheduler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scheduler").finish_non_exhaustive()
    }
}

impl Backend for Scheduler {
    fn signal(&self, signal: EntitySignal) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let options = SignalEntityOptions {
                input: signal.input.map(|input| input.to_string()),
                scheduled_time: signal.at.map(schedule_time),
                ..SignalEntityOptions::default()
            };
            let mut client = self.0.clone();
            let sent =
                client.signal_entity_with_options(&signal.entity, &signal.operation, options);
            sent.await.map_err(|error| fault("send a signal", &error))
        })
    }

    fn entity<'a>(&'a self, entity: &'a EntityId) -> BoxFuture<'a, Result<Option<String>>> {
        Box::pin(async move {
            let found = self.0.clone().get_entity(entity, true).await;
            let found = found.map_err(|error| fault("read an entity", &error))?;
            Ok(found.and_then(|entity| entity.serialized_state))
        })
    }

    fn start(&self, start: RunStart) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let refused = |error: &anyhow::Error| fault("start an orchestration", error);
            let version = Some(start.version.as_str()).filter(|version| !version.is_empty());
            let request = start_request(&start.id, &start.name, version, start.input);
            let mut request = request.map_err(|_| wrong_start())?;
            // Without a rule the service can replace an instance that ended.
            let in_use = [
                OrchestrationStatus::Running,
                OrchestrationStatus::Completed,
                OrchestrationStatus::Failed,
                OrchestrationStatus::Canceled,
                OrchestrationStatus::Terminated,
                OrchestrationStatus::Pending,
                OrchestrationStatus::Suspended,
            ];
            let rule = reuse_policy(&in_use.map(i32::from)).map_err(|error| refused(&error))?;
            request.orchestration_id_reuse_policy = Some(rule);
            let started = self.0.clone().schedule(request).await;
            started.map(drop).map_err(|error| refused(&error))
        })
    }

    fn run<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<OrchestrationInfo>>> {
        Box::pin(async move {
            let found = self.0.clone().get(id, true).await;
            let found = found.map_err(|error| fault("read an orchestration", &error))?;
            found.map(state_of).transpose()
        })
    }

    fn raise<'a>(
        &'a self,
        id: &'a str,
        event: &'a str,
        input: Option<Value>,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let sent = self.0.clone().raise_event(id, event, input).await;
            sent.map_err(|error| fault("send an event", &error))
        })
    }

    fn terminate<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let ended = self.0.clone().terminate(id, None, true).await;
            ended.map_err(|error| fault("end an orchestration", &error))
        })
    }

    fn purge<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let removed = self.0.clone().purge(id, true).await;
            let removed = removed.map_err(|error| fault("remove an orchestration", &error))?;
            Ok(removed.deleted_instance_count > 0)
        })
    }
}

fn schedule_time(time: SystemTime) -> ScheduleTime {
    ScheduleTime::Aware(chrono::DateTime::<chrono::Utc>::from(time).fixed_offset())
}

/// The start has no name or no id, or its id is the one of an entity.
pub(super) fn wrong_start() -> Error {
    Error::new(
        ErrorKind::InvalidValue,
        "An orchestration needs a name and an id that does not look like the one of an entity.",
    )
}

/// Reads the answer of the service.
pub(super) fn state_of(state: OrchestrationState) -> Result<OrchestrationInfo> {
    let phase = match state.orchestration_status() {
        OrchestrationStatus::Pending => RunPhase::Pending,
        OrchestrationStatus::Running | OrchestrationStatus::ContinuedAsNew => RunPhase::Running,
        OrchestrationStatus::Suspended => RunPhase::Suspended,
        OrchestrationStatus::Completed => RunPhase::Completed,
        OrchestrationStatus::Failed => RunPhase::Failed,
        OrchestrationStatus::Terminated => RunPhase::Terminated,
        OrchestrationStatus::Canceled => RunPhase::Cancelled,
    };
    let time = |time: Option<_>| time.and_then(|time| SystemTime::try_from(time).ok());
    Ok(OrchestrationInfo {
        id: state.instance_id,
        name: state.name,
        version: state.version.unwrap_or_default(),
        phase,
        status: value(state.custom_status.as_deref())?,
        output: value(state.output.as_deref())?,
        failure: state.failure_details.map(|failure| RunFailure {
            kind: failure.error_type,
            message: failure.error_message,
        }),
        parent: state.parent_instance_id,
        created: time(state.created_timestamp),
        updated: time(state.last_updated_timestamp),
    })
}

fn value(text: Option<&str>) -> Result<Option<Value>> {
    let text = text.filter(|text| !text.is_empty());
    let value = text.map(serde_json::from_str).transpose();
    value.map_err(|_| {
        Error::new(
            ErrorKind::IntegrationInvalidResponse,
            "The scheduler gave the state of an orchestration that is no JSON.",
        )
    })
}

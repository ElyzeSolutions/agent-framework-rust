//! Brings one message through one group of edges.

use std::sync::{Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::{Value, json};

use super::{RunnerContext, all};
use crate::graph::list;
use crate::{
    DataValue, Delivery, EdgeGroup, EdgeGroupKind, Executor, SwitchCase, WorkflowGraph,
    WorkflowMessage,
};

/// What happened to a message at a group of edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeliveryStatus {
    /// At least one executor got it.
    Delivered,
    /// It waits for messages of the other sources.
    Buffered,
    /// The condition of the edge is false.
    ConditionFalse,
    /// No target takes its type.
    TypeMismatch,
    /// It is for an executor that is not a target here.
    TargetMismatch,
    /// A condition or a selection failed. Only the trace has this status: the caller gets the error.
    Exception,
}

impl DeliveryStatus {
    /// The text in the trace.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::Buffered => "buffered",
            Self::ConditionFalse => "dropped condition evaluated to false",
            Self::TypeMismatch => "dropped type mismatch",
            Self::TargetMismatch => "dropped target mismatch",
            Self::Exception => "exception",
        }
    }

    /// True when an executor got the message, or will get it.
    #[must_use]
    pub const fn is_delivered(self) -> bool {
        matches!(self, Self::Delivered | Self::Buffered)
    }

    /// True when the group took the message, even if a condition then stopped it.
    #[must_use]
    pub const fn is_handled(self) -> bool {
        matches!(
            self,
            Self::Delivered | Self::Buffered | Self::ConditionFalse
        )
    }
}

impl std::fmt::Display for DeliveryStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

type Buffer = Vec<(String, Vec<WorkflowMessage>)>;

/// A group of edges with its executors. A fan-in keeps its collected messages here.
pub struct EdgeRunner {
    group: EdgeGroup,
    targets: Vec<Executor>,
    target_ids: Vec<String>,
    buffer: Mutex<Buffer>,
}

/// The way of one message through a group of edges, see [`EdgeRunner::route`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Route {
    /// What happened to the message.
    pub status: DeliveryStatus,
    /// The executors that must run now, each with its message.
    pub runs: Vec<(Executor, Delivery)>,
}

impl From<DeliveryStatus> for Route {
    fn from(status: DeliveryStatus) -> Self {
        Self {
            status,
            runs: Vec::new(),
        }
    }
}

impl EdgeRunner {
    /// Connects a group with the executors of its graph.
    ///
    /// # Errors
    ///
    /// A target of the group is not in the graph.
    pub fn new(group: EdgeGroup, graph: &WorkflowGraph) -> Result<Self> {
        let target_ids: Vec<String> = group.target_ids().into_iter().map(str::to_owned).collect();
        let targets = target_ids
            .iter()
            .map(|id| {
                graph.executor(id).cloned().ok_or_else(|| {
                    let text = format!("Executor '{id}' is not present in the workflow graph");
                    Error::new(ErrorKind::Workflow, text)
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            group,
            targets,
            target_ids,
            buffer: Mutex::default(),
        })
    }

    /// The group.
    #[must_use]
    pub fn group(&self) -> &EdgeGroup {
        &self.group
    }

    fn buffer(&self) -> MutexGuard<'_, Buffer> {
        self.buffer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Brings a message to the right targets and waits until they are done. When one target fails, the others stop.
    ///
    /// # Errors
    ///
    /// A condition, a selection or an executor failed.
    pub async fn deliver(
        &self,
        message: WorkflowMessage,
        context: &RunnerContext,
    ) -> Result<DeliveryStatus> {
        let Route { status, runs } = {
            let work = context.facts.spans().edge_group(&self.group, &message);
            let route = work.around(self.route(message)).await;
            let status = route.as_ref().map(|route| route.status);
            work.delivered(status.unwrap_or(DeliveryStatus::Exception));
            route?
        };
        // All targets work at the same time. The first error drops the rest where it waits.
        let work = runs.into_iter().map(|(executor, delivery)| async move {
            executor
                .execute(delivery, &context.board, &context.facts)
                .await
        });
        all(work).await?;
        Ok(status)
    }

    /// Finds the executors that get a message, and runs none of them. A fan-in keeps the message until the others are there.
    ///
    /// It has no spans, so that a host can do it again for the same message, for example in a replay.
    ///
    /// # Errors
    ///
    /// A condition or a selection failed.
    pub async fn route(&self, message: WorkflowMessage) -> Result<Route> {
        if let Some(target) = &message.target_id
            && !self.target_ids.contains(target)
        {
            return Ok(DeliveryStatus::TargetMismatch.into());
        }
        match self.group.kind() {
            EdgeGroupKind::FanIn => Ok(self.collect(message)),
            EdgeGroupKind::Single | EdgeGroupKind::Internal => self.one(message).await,
            EdgeGroupKind::FanOut(_) | EdgeGroupKind::Switch(_) => self.spread(message).await,
        }
    }

    async fn one(&self, message: WorkflowMessage) -> Result<Route> {
        let (Some(executor), [edge, ..]) = (self.targets.first(), self.group.edges()) else {
            return Ok(DeliveryStatus::TargetMismatch.into());
        };
        if !executor.can_handle(&message) {
            return Ok(DeliveryStatus::TypeMismatch.into());
        }
        if !edge.is_open(&message.data).await? {
            return Ok(DeliveryStatus::ConditionFalse.into());
        }
        Ok(Self::run(vec![executor.clone()], &message))
    }

    async fn spread(&self, message: WorkflowMessage) -> Result<Route> {
        if !self.targets.iter().any(|one| one.can_handle(&message)) {
            return Ok(DeliveryStatus::TypeMismatch.into());
        }
        let mut chosen = self.choose(&message.data).await?;
        if let Some(target) = &message.target_id {
            if !chosen.contains(target) {
                return Ok(DeliveryStatus::TargetMismatch.into());
            }
            chosen.retain(|id| id == target);
        }
        let takers: Vec<Executor> = chosen
            .iter()
            .filter_map(|id| self.target(id))
            .filter(|executor| executor.can_handle(&message))
            .cloned()
            .collect();
        if takers.is_empty() {
            return Ok(DeliveryStatus::TypeMismatch.into());
        }
        Ok(Self::run(takers, &message))
    }

    fn target(&self, id: &str) -> Option<&Executor> {
        self.targets.iter().find(|executor| executor.id() == id)
    }

    async fn choose(&self, data: &DataValue) -> Result<Vec<String>> {
        match self.group.kind() {
            EdgeGroupKind::FanOut(Some(selection)) => {
                selection.choose(data, &self.target_ids).await
            }
            EdgeGroupKind::Switch(cases) => {
                for case in cases {
                    // The first branch that fits wins, so later conditions are not asked.
                    match case {
                        SwitchCase::Case { condition, .. } if !condition.is_true(data).await? => {}
                        fits => return Ok(vec![fits.target_id().to_owned()]),
                    }
                }
                Ok(Vec::new())
            }
            _ => Ok(self.target_ids.clone()),
        }
    }

    fn run(executors: Vec<Executor>, message: &WorkflowMessage) -> Route {
        let runs = executors
            .into_iter()
            .map(|executor| {
                let sources = vec![message.source_id.clone()];
                let message = message.clone();
                (executor, Delivery { message, sources })
            })
            .collect();
        Route {
            status: DeliveryStatus::Delivered,
            runs,
        }
    }

    /// Keeps the message. When each source has sent one, all of them go to the target as one list.
    fn collect(&self, message: WorkflowMessage) -> Route {
        let Some(executor) = self.targets.first() else {
            return DeliveryStatus::TargetMismatch.into();
        };
        if !executor.can_take(&DataValue::list(vec![message.data.clone()])) {
            return DeliveryStatus::TypeMismatch.into();
        }
        let mut buffer = self.buffer();
        match buffer.iter_mut().find(|(id, _)| *id == message.source_id) {
            Some((_, messages)) => messages.push(message),
            None => buffer.push((message.source_id.clone(), vec![message])),
        }
        let sources = self.group.source_ids();
        let has_message = |source: &&str| buffer.iter().any(|(id, _)| id == source);
        if !sources.iter().all(has_message) {
            return DeliveryStatus::Buffered.into();
        }
        let mut parts = std::mem::take(&mut *buffer);
        drop(buffer);
        // The order of the edges counts, not the order in which the sources were ready.
        parts.sort_by_key(|(id, _)| sources.iter().position(|source| source == id));
        let messages: Vec<WorkflowMessage> = parts.into_iter().flat_map(|(_, all)| all).collect();
        let items = messages.iter().map(|one| one.data.clone()).collect();
        let mut message = WorkflowMessage::new(DataValue::list(items), self.group.kind_name());
        // Each message can be a list of an earlier fan-in, so it can have several.
        let places = messages.into_iter().flat_map(|one| one.trace_contexts);
        message.trace_contexts = places.collect();
        let sources = sources.into_iter().map(str::to_owned).collect();
        Route {
            status: DeliveryStatus::Delivered,
            runs: vec![(executor.clone(), Delivery { message, sources })],
        }
    }

    /// The name of this group in a checkpoint. It has no random part, so another process finds its group.
    pub(crate) fn key(&self) -> String {
        let mut edges: Vec<(&str, &str)> = self
            .group
            .edges()
            .iter()
            .map(|edge| (edge.source_id(), edge.target_id()))
            .collect();
        edges.sort_unstable();
        format!("{}:{}", self.group.kind_name(), json!(edges))
    }

    /// The collected messages for a checkpoint. `None` when there are none.
    pub(crate) fn save(&self) -> Result<Option<Value>> {
        let buffer = self.buffer();
        if buffer.is_empty() {
            return Ok(None);
        }
        let mut sources = JsonMap::new();
        for (source, messages) in &*buffer {
            sources.insert(source.clone(), serde_json::to_value(messages)?);
        }
        Ok(Some(json!({"buffer": sources})))
    }

    /// Takes the collected messages of a checkpoint, and forgets all that are here.
    pub(crate) fn restore(&self, saved: Option<Value>) -> Result<()> {
        let mut buffer = self.buffer();
        buffer.clear();
        let Some(saved) = saved else {
            return Ok(());
        };
        let malformed = |source: Option<serde_json::Error>| {
            let id = self.group.id();
            let text =
                format!("Fan-in buffer for edge group {id} is malformed. Unable to restore.");
            let error = Error::new(ErrorKind::WorkflowCheckpoint, text);
            match source {
                Some(source) => error.with_source(source),
                None => error,
            }
        };
        let Value::Object(mut saved) = saved else {
            return Err(malformed(None));
        };
        match saved.remove("buffer") {
            None => Ok(()),
            Some(Value::Object(sources)) => {
                for (source, messages) in sources {
                    let messages =
                        serde_json::from_value(messages).map_err(|error| malformed(Some(error)))?;
                    buffer.push((source, messages));
                }
                Ok(())
            }
            Some(_) => Err(malformed(None)),
        }
    }
}

impl std::fmt::Debug for EdgeRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdgeRunner")
            .field("group", &self.group.id())
            .field("targets", &list(&self.target_ids))
            .finish_non_exhaustive()
    }
}

//! What a finished run gives.

use crate::{DataValue, RequestInfo, RunState, WorkflowData, WorkflowEvent};

/// The result of a run.
#[derive(Debug, Clone, Default)]
pub struct WorkflowResult {
    events: Vec<WorkflowEvent>,
    states: Vec<RunState>,
}

impl WorkflowResult {
    /// Sorts the events of a run.
    pub(crate) fn add(&mut self, event: &WorkflowEvent) {
        match event {
            WorkflowEvent::Started => {}
            WorkflowEvent::Status { state } => self.states.push(*state),
            event => self.events.push(event.clone()),
        }
    }

    /// All events without the start and the states.
    #[must_use]
    pub fn events(&self) -> &[WorkflowEvent] {
        &self.events
    }

    /// The outputs of the workflow.
    #[must_use]
    pub fn output_values(&self) -> Vec<&DataValue> {
        let outputs = self.events.iter().filter_map(|event| match event {
            WorkflowEvent::Output { data, .. } => Some(data),
            _ => None,
        });
        outputs.collect()
    }

    /// The outputs of the workflow that are of this type.
    #[must_use]
    pub fn outputs<T: WorkflowData>(&self) -> Vec<T> {
        let outputs = self.output_values().into_iter();
        outputs.filter_map(DataValue::get).collect()
    }

    /// The outputs of executors in the middle of the workflow.
    #[must_use]
    pub fn intermediate_values(&self) -> Vec<&DataValue> {
        let outputs = self.events.iter().filter_map(|event| match event {
            WorkflowEvent::Intermediate { data, .. } => Some(data),
            _ => None,
        });
        outputs.collect()
    }

    /// The outputs of executors in the middle of the workflow that are of this type.
    #[must_use]
    pub fn intermediate_outputs<T: WorkflowData>(&self) -> Vec<T> {
        let outputs = self.intermediate_values().into_iter();
        outputs.filter_map(DataValue::get).collect()
    }

    /// True when an executor ended the run, see [`Context::halt`](crate::Context::halt).
    #[must_use]
    pub fn is_halted(&self) -> bool {
        let is_halt = |event| matches!(event, &WorkflowEvent::Halted { .. });
        self.events.iter().any(is_halt)
    }

    /// The requests to the outside that this run made. A run that an executor ended has none, because nobody can answer them.
    #[must_use]
    pub fn requests(&self) -> Vec<&RequestInfo> {
        if self.is_halted() {
            return Vec::new();
        }
        let requests = self.events.iter().filter_map(|event| match event {
            WorkflowEvent::Request(request) => Some(request),
            _ => None,
        });
        requests.collect()
    }

    /// The state at the end.
    #[must_use]
    pub fn final_state(&self) -> Option<RunState> {
        self.states.last().copied()
    }

    /// All states, in order.
    #[must_use]
    pub fn states(&self) -> &[RunState] {
        &self.states
    }
}

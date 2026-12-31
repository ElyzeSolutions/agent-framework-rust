//! The steps of a workflow as items of an answer.

use agent_framework_core::types::{AgentResponseUpdate, Error, ErrorKind, Result};
use agent_framework_hosting::new_id;
use agent_framework_workflows::{DataValue, WorkflowEvent};
use serde_json::{Value, json};

use super::Writer;
use crate::contents::error_text;
use crate::responses::payload::now;

/// What the caller hears when nobody chose a text for a failure.
const GENERAL: &str = "An error occurred while executing the workflow.";

/// Whether an answer has an item for each step of a workflow.
///
/// The item is `executor_action`, as in the .NET version. The API of OpenAI does not have it, so show the steps only to a client that
/// knows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StepRule {
    /// No items for the steps.
    #[default]
    Hide,
    /// The name of each step, and how it ended.
    Show,
    /// Also what each step gave to the next ones. A workflow does not show this in its answer, and it can be private.
    ShowResults,
}

/// The items of the steps that still run.
#[derive(Default)]
pub(in crate::responses) struct Steps {
    pub(in crate::responses) rule: StepRule,
    open: Vec<(usize, Value)>,
}

impl Writer {
    /// Reads the event of a workflow in an update. `false`: the update has none, or the caller sees no steps.
    ///
    /// Steps can run at the same time as an answer of another step grows, so they end no other item.
    pub(super) fn step(&mut self, update: &AgentResponseUpdate) -> Result<bool> {
        if self.steps.rule == StepRule::Hide {
            return Ok(false);
        }
        // A program that stands between the workflow and the server can choose the text of a failure.
        let reason = || {
            let mut contents = update.contents.iter();
            contents
                .find_map(error_text)
                .unwrap_or_else(|| GENERAL.to_owned())
        };
        match update.raw.get::<WorkflowEvent>() {
            Some(WorkflowEvent::ExecutorInvoked { executor_id, .. }) => {
                let item = new_item(executor_id);
                let index = self.begin(item.clone());
                self.steps.open.push((index, item));
            }
            Some(WorkflowEvent::ExecutorCompleted { executor_id, data }) => {
                let shows = self.steps.rule == StepRule::ShowResults;
                let result = shows.then(|| result(data)).flatten();
                let more = result.map(|result| ("result", result));
                self.end_step(executor_id, "completed", more);
            }
            Some(WorkflowEvent::ExecutorFailed { executor_id, .. }) => {
                let reason = reason();
                self.reason = Some(reason.clone());
                self.end_step(executor_id, "failed", Some(("error", Value::from(reason))));
            }
            Some(WorkflowEvent::Failed { .. }) => {
                self.reason = Some(reason());
                return Err(Error::new(ErrorKind::Workflow, "the workflow failed"));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Ends the oldest open item of this step. A step without one gets an item now.
    fn end_step(&mut self, executor_id: &str, status: &str, more: Option<(&str, Value)>) {
        let mut open = self.steps.open.iter();
        let place =
            open.position(|(_, item)| item.get("executor_id").is_some_and(|id| id == executor_id));
        let (index, item) = if let Some(place) = place {
            self.steps.open.remove(place)
        } else {
            let item = new_item(executor_id);
            (self.begin(item.clone()), item)
        };
        self.close_step(index, item, status, more);
    }

    fn close_step(
        &mut self,
        index: usize,
        mut item: Value,
        status: &str,
        more: Option<(&str, Value)>,
    ) {
        if let Some(fields) = item.as_object_mut() {
            fields.insert("status".to_owned(), Value::from(status));
            fields.extend(more.map(|(key, value)| (key.to_owned(), value)));
        }
        self.finish(index, item);
    }

    /// Ends the steps that did not end themselves.
    pub(super) fn close_steps(&mut self) {
        let status = self.closing.clone();
        for (index, item) in std::mem::take(&mut self.steps.open) {
            self.close_step(index, item, &status, None);
        }
    }
}

fn new_item(executor_id: &str) -> Value {
    json!({
        "type": super::writer::STEP,
        "id": new_id("item"),
        "executor_id": executor_id,
        "status": "in_progress",
        "created_at": now(),
    })
}

/// What the step gave: nothing, one value, or a list of them. A value that has no JSON gives nothing, and the run goes on.
fn result(data: &[DataValue]) -> Option<Value> {
    match data {
        [] => None,
        [one] => one.to_json().ok(),
        all => {
            let all = all.iter().map(DataValue::to_json);
            all.collect::<Result<Vec<_>>>().ok().map(Value::Array)
        }
    }
}

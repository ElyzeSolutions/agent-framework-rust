//! Finds a model service that still works after the agent ended. A checkpoint cannot keep such work.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, OperationState, Result};
use agent_framework_workflows::{Workflow, WorkflowEvent};

use super::writes::misuse;

/// An executor, and one answer of its model.
type Key = (String, Option<String>);

/// The answers of models that did not end yet.
pub(super) struct Unfinished {
    open: HashSet<Key>,
    /// The answer that each executor makes now.
    active: HashMap<String, Option<String>>,
    /// An executor with a workflow inside shows the answers of several agents.
    nested: HashSet<String>,
}

fn still_works<T>() -> Result<T> {
    Err(misuse(
        "Native workflows cannot checkpoint unfinished provider background output.",
    ))
}

impl Unfinished {
    pub(super) fn new(workflow: &Workflow) -> Self {
        let executors = workflow.graph().executors().iter();
        let nested = executors.filter(|one| one.workflow().is_some());
        Self {
            open: HashSet::new(),
            active: HashMap::new(),
            nested: nested.map(|one| one.id().to_owned()).collect(),
        }
    }

    fn key(&mut self, executor: &str, response: Option<&str>) -> Key {
        let named = |id: Option<&str>| (executor.to_owned(), id.map(str::to_owned));
        if self.nested.contains(executor) {
            return named(response);
        }
        let Some(response) = response else {
            let active = self.active.entry(executor.to_owned()).or_default();
            return (executor.to_owned(), active.clone());
        };
        let had_no_id = self.active.get(executor).is_some_and(Option::is_none);
        let of_executor = self.open.iter().filter(|(id, _)| id == executor).count();
        // The answer got its id later.
        if had_no_id && of_executor == 1 && self.open.remove(&named(None)) {
            self.open.insert(named(Some(response)));
        }
        let active = Some(response.to_owned());
        self.active.insert(executor.to_owned(), active);
        named(Some(response))
    }

    fn end(&mut self, executor: &str, response: Option<&str>) {
        // The workflow inside shows the end of an answer only with its id.
        if self.nested.contains(executor) && response.is_none() {
            return;
        }
        let key = self.key(executor, response);
        self.open.remove(&key);
        if self.active.get(executor) == Some(&key.1) {
            self.active.remove(executor);
        }
    }

    fn update(&mut self, executor: &str, update: &AgentResponseUpdate) -> Result<()> {
        let response = update.response_id.as_deref();
        let has_token = update.continuation_token.is_some();
        match update.operation_state {
            Some(OperationState::Terminal) => self.end(executor, response),
            None if !has_token => self.end(executor, response),
            // A model in the foreground also gives tokens while it works. Only the state says that it is such a one.
            None => return still_works(),
            Some(OperationState::InProgress) => {
                let key = self.key(executor, response);
                if has_token {
                    self.open.insert(key);
                }
            }
        }
        Ok(())
    }

    /// Looks at an event of the workflow.
    pub(super) fn see(&mut self, event: &WorkflowEvent) -> Result<()> {
        if let (Some(executor), Some(data)) = (event.executor_id(), event.data()) {
            if let Some(update) = data.downcast_ref::<AgentResponseUpdate>() {
                self.update(executor, update)?;
            } else if let Some(response) = data.downcast_ref::<AgentResponse>() {
                if response.continuation_token.is_some() {
                    return still_works();
                }
                self.end(executor, response.response_id.as_deref());
            }
        }
        match event {
            WorkflowEvent::ExecutorCompleted { executor_id, .. }
                if self.open.iter().any(|(id, _)| **id == **executor_id) =>
            {
                still_works()
            }
            WorkflowEvent::SuperstepCompleted { .. } => self.check(),
            _ => Ok(()),
        }
    }

    pub(super) fn check(&self) -> Result<()> {
        if self.open.is_empty() {
            Ok(())
        } else {
            still_works()
        }
    }
}

/// True for an update that only says that an answer ended. The caller learns it in another way.
pub(super) fn is_empty_end(event: &WorkflowEvent) -> bool {
    let WorkflowEvent::Intermediate { data, .. } = event else {
        return false;
    };
    let update = data.downcast_ref::<AgentResponseUpdate>();
    update.is_some_and(|update| {
        update.contents.is_empty() && update.operation_state == Some(OperationState::Terminal)
    })
}

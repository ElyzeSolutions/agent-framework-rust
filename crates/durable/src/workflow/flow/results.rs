//! What comes out of a step: outputs, progress and messages for the next executors.

use agent_framework_core::types::Result;
use agent_framework_workflows::{
    AgentExecutorResponse, DataValue, MessageKind, SubWorkflow, WorkflowEvent, WorkflowMessage,
    Yielded,
};

use super::super::ledger::with_address;
use super::super::replay::at_once;
use super::super::wire::InnerResult;
use super::{Child, Finished, Flow, Outcome, Wave};

impl Flow<'_> {
    /// Shows and routes what a step gave.
    pub(super) fn settle(&mut self, done: Finished, next: &mut Wave) -> Result<()> {
        let id = done.executor.id().to_owned();
        let input = &done.delivery.message.data;
        match done.result {
            Outcome::Asked => {}
            Outcome::Agent(answer) => {
                if let Some(answer) = answer.downcast_ref::<AgentExecutorResponse>() {
                    self.give(&id, DataValue::new(answer.agent_response.clone()))?;
                }
                self.completed(&id)?;
                self.route(WorkflowMessage::new(answer, id), input, "", next)?;
            }
            Outcome::Step(output) if !output.is_admitted => {}
            Outcome::Step(output) => {
                if done.delivery.message.kind == MessageKind::Response {
                    self.invoked(&id)?;
                }
                for event in output.events {
                    match event {
                        WorkflowEvent::Output { data, .. } => {
                            self.outputs.push(data.clone());
                            self.tell(WorkflowEvent::Output {
                                executor_id: id.as_str().into(),
                                data,
                            })?;
                        }
                        WorkflowEvent::Intermediate { data, .. } => self.show_way(&id, data)?,
                        other => self.tell(other)?,
                    }
                }
                self.completed(&id)?;
                for mut message in output.messages {
                    message.data = with_address(message.data);
                    self.route(message, input, "", next)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn settle_child(&mut self, child: &Child, next: &mut Wave) -> Result<()> {
        let id = child.executor.id();
        let result = self.succeeded(id, self.replay.result(&child.step))?;
        let result = InnerResult::read(result.as_deref())?;
        let is_direct = child
            .executor
            .sub_workflow()
            .is_some_and(SubWorkflow::has_direct_output);
        for data in result.progress {
            self.show_way(id, data)?;
        }
        if is_direct {
            for data in result.outputs {
                self.give(id, data)?;
            }
            return self.completed(id);
        }
        self.completed(id)?;
        for data in result.outputs {
            let message = WorkflowMessage::new(with_address(data), id);
            self.route(message, &child.data, &child.instance, next)?;
        }
        Ok(())
    }

    pub(super) fn completed(&self, executor: &str) -> Result<()> {
        self.tell(WorkflowEvent::ExecutorCompleted {
            executor_id: executor.into(),
            data: Vec::new(),
        })
    }

    /// An output, as the author of the workflow chose it for this executor.
    pub(super) fn give(&mut self, executor: &str, data: DataValue) -> Result<()> {
        match self.plan.workflow.designation().classify(executor) {
            Some(Yielded::Output) => {
                self.outputs.push(data.clone());
                self.tell(WorkflowEvent::Output {
                    executor_id: executor.into(),
                    data,
                })
            }
            Some(Yielded::Intermediate) => self.show_way(executor, data),
            None => Ok(()),
        }
    }

    /// Shows progress to the reader of this workflow, and to the one around it.
    pub(super) fn show_way(&mut self, executor: &str, data: DataValue) -> Result<()> {
        if self.plan.shows_events && !self.place.path.is_empty() {
            self.shown.push(data.clone());
        }
        self.tell(WorkflowEvent::Intermediate {
            executor_id: executor.into(),
            data,
        })
    }

    pub(super) fn route(
        &mut self,
        message: WorkflowMessage,
        input: &DataValue,
        scope: &str,
        next: &mut Wave,
    ) -> Result<()> {
        self.agents
            .ledger
            .learn(&message.data, Some(input), scope)?;
        for edges in &self.edges {
            if !edges
                .group()
                .source_ids()
                .contains(&message.source_id.as_str())
            {
                continue;
            }
            let route = at_once(edges.route(message.clone()))?;
            for (executor, delivery) in route.runs {
                next.add(executor, delivery);
            }
        }
        Ok(())
    }
}

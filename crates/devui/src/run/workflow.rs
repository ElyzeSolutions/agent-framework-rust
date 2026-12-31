//! The run of a workflow.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Environment, Settings};
use agent_framework_workflows::{
    CheckpointStorage, RequestInfo, Workflow, WorkflowCheckpoint, WorkflowEvent, WorkflowRun,
};
use serde_json::Value;

use super::job::{Failure, Job};
use crate::conversation::{Conversation, ConversationCheckpoints};
use crate::entity::Entity;
use crate::input::{fit_answer, read_answers, read_workflow_input};
use crate::map::short_id;

const NO_CHECKPOINT: &str = "Cannot process HIL responses without a checkpoint. Workflows using HIL must be configured with \
     checkpoint_storage in constructor and a checkpoint must exist before sending responses.";

impl Job {
    pub(super) async fn workflow(
        &mut self,
        entity: &Entity,
        workflow: &Workflow,
    ) -> Result<(), Failure> {
        let conversation = self.workflow_session();
        let runner = Arc::clone(&self.runner);
        let _turn = runner.conversations.turn(conversation.id()).await;
        // A workflow has one run at a time. The next one waits here.
        let mut first = entity.first_checkpoint.lock().await;
        let checkpoints = conversation.checkpoints().clone();
        let answers = read_answers(&self.order.input);
        let mut checkpoint = self.order.checkpoint_id.clone();
        if answers.is_some() && checkpoint.is_none() {
            checkpoint = checkpoints.newest(workflow.name());
        }
        let is_new = checkpoint.is_none();
        let known = checkpoints.items().len();
        let (what, run) = match (answers.filter(|answers| !answers.is_empty()), checkpoint) {
            (Some(_), None) => {
                let error = Error::new(ErrorKind::InvalidValue, NO_CHECKPOINT);
                let text = Some(NO_CHECKPOINT.to_owned());
                return Err(Failure {
                    text,
                    ..Failure::new("Workflow execution", error)
                });
            }
            (Some(answers), Some(id)) => {
                let what = "Failed to send HIL responses";
                let run = answer(workflow, &checkpoints, id, answers).await;
                (what, run.map_err(|error| explain(what, error))?)
            }
            (None, Some(id)) => (
                "Cannot resume from checkpoint",
                workflow.resume().checkpoint(id),
            ),
            (None, None) => {
                let failed = |error| Failure::new("Workflow execution", error);
                let schema = entity.input.as_ref();
                let kinds = workflow.input_types();
                let input =
                    read_workflow_input(&self.order.input, &kinds, schema).map_err(failed)?;
                if let Some(first) = &*first {
                    clear(workflow, first).await.map_err(failed)?;
                }
                ("Workflow execution error", workflow.run(input))
            }
        };
        let run = run.storage(Arc::new(checkpoints.clone())).stop(&self.stop);
        let result = self.follow(entity, run, what).await;
        if is_new && first.is_none() {
            *first = checkpoints.after(known).and_then(without_messages);
        }
        result
    }

    /// The conversation that keeps the checkpoints. A run without one gets a new one, and so does a run whose conversation is gone.
    fn workflow_session(&mut self) -> Conversation {
        let id = self.order.conversation.take();
        let id = id.unwrap_or_else(|| short_id(&format!("session_{}_", self.entity_id), 8));
        self.order.conversation = Some(id.clone());
        let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let created = created.map_or(0, |time| time.as_secs());
        let metadata = [
            ("entity_id", self.entity_id.clone()),
            ("type", "workflow_session".to_owned()),
            ("created_at", created.to_string()),
        ];
        let metadata = metadata.map(|(name, value)| (name.to_owned(), value.into()));
        self.runner
            .conversations
            .create(JsonMap::from_iter(metadata), Some(id))
    }

    /// Gives the events of a run to the reader.
    async fn follow(
        &mut self,
        entity: &Entity,
        run: WorkflowRun,
        what: &'static str,
    ) -> Result<(), Failure> {
        let mut stream = run.stream();
        let mut told = None;
        while let Some(event) = futures_util::StreamExt::next(&mut stream).await {
            let event = event.map_err(|error| {
                let mut failure = explain(what, error);
                // The workflow can tell more than its error, for example in which field a value is wrong.
                failure.text = told.take().or(failure.text);
                failure
            })?;
            let schema = match &event {
                WorkflowEvent::Request(question) => {
                    entity.answer_schema(&question.data.data_type().to_string())
                }
                WorkflowEvent::Failed { details } => {
                    told = details.extra.as_ref().map(|extra| {
                        let extra = Value::Object(extra.clone());
                        format!("{what}: {} (extra: {extra})", details.message)
                    });
                    // The error that comes next has the whole text.
                    continue;
                }
                _ => None,
            };
            let events = self.mapper.workflow(&event, schema);
            self.send(events).await;
        }
        Ok(())
    }
}

fn explain(what: &'static str, error: Error) -> Failure {
    Failure {
        text: Some(format!("{what}: {error}")),
        ..Failure::new("Workflow execution", error)
    }
}

/// A run that gives the answers of a person to the questions of a checkpoint.
async fn answer(
    workflow: &Workflow,
    checkpoints: &ConversationCheckpoints,
    id: String,
    answers: JsonMap,
) -> Result<WorkflowRun> {
    let saved = checkpoints.load(&id).await?;
    let questions: &BTreeMap<String, RequestInfo> = &saved.pending_request_info_events;
    let mut run = workflow.resume().checkpoint(id);
    for (question, value) in answers {
        let value = fit_answer(questions.get(&question), value)?;
        run = run.answer(question, value);
    }
    Ok(run)
}

/// The state of a workflow before its first run, for the start of each later one.
fn without_messages(mut checkpoint: WorkflowCheckpoint) -> Option<WorkflowCheckpoint> {
    checkpoint.messages.clear();
    checkpoint
        .pending_request_info_events
        .is_empty()
        .then_some(checkpoint)
}

/// Takes away what the run before left in the workflow: messages of a stopped run, open questions, and the memory of its agents. They
/// belong to another conversation, and each conversation has its own checkpoints.
async fn clear(workflow: &Workflow, first: &WorkflowCheckpoint) -> Result<()> {
    let storage = ConversationCheckpoints::new();
    let id = storage.save(first).await?;
    // Nobody asked for this run, so it makes no spans.
    let quiet = Telemetry::new(&Settings::new("").with_environment(Environment::empty()))?;
    quiet.disable();
    workflow
        .resume()
        .checkpoint(id)
        .storage(Arc::new(storage))
        .value(quiet)
        .await?;
    Ok(())
}

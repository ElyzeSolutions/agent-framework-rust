//! Runs the agents of a workflow. Each one is an entity, so its conversation stays for the whole run.

use std::collections::HashMap;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Message, Result};
use agent_framework_workflows::{AgentExecutorResponse, AgentView, DataValue, Delivery, Executor};
use serde_json::Value;

use super::ledger::{Ledger, Placed, answers_in};
use super::replay::{Replay, Step, StepResult};
use crate::entity::RUN;
use crate::invalid;
use crate::names::{AddressVersion, AgentSessionId, scoped_executor_id};
use crate::request::RunRequest;
use crate::state::{Outcome, outcome_of};

/// The short text of a request is only for a person who looks at the scheduler.
const PREVIEW: usize = 1024;

/// The agents of a run.
pub(super) struct Agents {
    workflow: String,
    address: AddressVersion,
    pub(super) ledger: Ledger,
    /// Messages for agents that did not run yet.
    quiet: HashMap<String, Vec<Placed>>,
}

/// A turn of an agent that is not finished.
pub(super) struct Turn {
    input: u64,
    seen: Vec<Placed>,
}

/// What an agent gave.
pub(super) enum Reply {
    Answer(DataValue),
    Questions(Vec<Content>),
}

impl Agents {
    pub(super) fn new(workflow: &str, address: AddressVersion, instance: String) -> Self {
        Self {
            workflow: workflow.to_owned(),
            address,
            ledger: Ledger::new(instance),
            quiet: HashMap::new(),
        }
    }

    /// Starts a turn of an agent. `None`: the agent only keeps the messages for its next turn.
    pub(super) fn start(
        &mut self,
        replay: &Replay,
        executor: &Executor,
        view: &AgentView,
        delivery: &Delivery,
    ) -> Result<Option<(Turn, Step)>> {
        let (agent, data) = (executor.id(), &delivery.message.data);
        let input = self.ledger.next_input(agent);
        let mut seen = self.quiet.remove(agent).unwrap_or_default();
        let answers = answers_in(data);
        let mut should_respond = true;
        for (ordinal, answer) in answers.iter().enumerate() {
            if let Some(prior) = answer.downcast_ref::<AgentExecutorResponse>() {
                let (messages, only_latest) = (view.select(prior), view.is_last_answer_only());
                let ledger = &mut self.ledger;
                seen.extend(ledger.place_seen(
                    agent,
                    input,
                    ordinal,
                    answer,
                    messages,
                    only_latest,
                )?);
            }
        }
        if answers.is_empty() {
            let request = view.request(data).ok_or_else(|| {
                invalid(format!(
                    "Agent executor '{agent}' cannot take {}.",
                    data.data_type()
                ))
            })?;
            should_respond = request.should_respond;
            seen.extend(self.ledger.place_new(agent, input, request.messages)?);
        }
        if !should_respond {
            self.quiet.insert(agent.to_owned(), seen);
            return Ok(None);
        }
        let mut new = self.ledger.unsent(agent, &seen);
        let all: Vec<Message> = seen.iter().map(|one| one.message.clone()).collect();
        if let Some(turn) = view.added_turn(&all) {
            let more = format!("{agent}/turn");
            new.extend(self.ledger.place_new(&more, input, vec![turn])?);
        }
        let request = Self::request(replay, new)?;
        let name = scoped_executor_id(&self.workflow, agent);
        let address = AgentSessionId::new(name, replay.instance()).with_version(self.address);
        let step = replay.call(&address.entity()?, RUN, &request.to_json()?);
        Ok(Some((Turn { input, seen }, step)))
    }

    fn request(replay: &Replay, new: Vec<Placed>) -> Result<RunRequest> {
        let text = new
            .last()
            .map_or_else(String::new, |one| one.message.text());
        let preview: String = text.chars().take(PREVIEW).collect();
        let mut request = RunRequest::new(preview, replay.new_id())?;
        request.created_at = Some(replay.now());
        request.orchestration_id = Some(replay.instance());
        request.context_message_ids = Some(new.iter().map(|one| one.id.clone()).collect());
        let messages = new.into_iter().map(|one| to_json(&one.message));
        request.context_messages = Some(messages.collect::<Result<_>>()?);
        Ok(request)
    }

    /// Drops the messages that wait for the next turn. The answers to the questions of an agent take their place, as without a
    /// scheduler.
    pub(super) fn drop_quiet(&mut self, agent: &str) {
        self.quiet.remove(agent);
    }

    /// Reads the result of a turn.
    pub(super) fn finish(&mut self, agent: &str, turn: Turn, result: StepResult) -> Result<Reply> {
        let failed = |text: &str| {
            Error::new(
                ErrorKind::Workflow,
                format!("Agent executor '{agent}' {text}"),
            )
        };
        let answer = result.map_err(|failure| failed(&format!("failed: {}", failure.message)))?;
        let answer: Value = serde_json::from_str(answer.as_deref().unwrap_or("null"))
            .map_err(|_| failed("gave an answer that is not JSON."))?;
        let response = crate::orchestration::agent::read(answer)?.response;
        let status = response.additional_properties.get("durable_status");
        if status.is_some_and(|status| status == "already_completed") {
            return Err(failed("returned an expired durable response."));
        }
        if outcome_of(&response) != Some(Outcome::Succeeded) {
            return Err(failed("returned a terminal runtime error."));
        }
        let questions: Vec<Content> = response.user_input_requests().cloned().collect();
        if !questions.is_empty() {
            return Ok(Reply::Questions(questions));
        }
        let answer = self.ledger.answer(agent, turn.input, turn.seen, response)?;
        Ok(Reply::Answer(answer))
    }
}

fn to_json(message: &Message) -> Result<JsonMap> {
    match serde_json::to_value(message)? {
        Value::Object(message) => Ok(message),
        _ => Err(invalid("A message must be a JSON object.")),
    }
}

//! The requests of a workflow to the outside, and the answers.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Content, ContentKind, Message, Result};
use agent_framework_workflows::{
    DataValue, RequestInfo, WorkflowData as _, agent_answer_messages, agent_question_id,
};
use serde_json::Value;

use super::replay::{Replay, Step};
use crate::invalid;
use crate::names::public_request_id;

/// The open requests of a run.
#[derive(Default)]
pub(super) struct Questions {
    /// In the order in which they came.
    open: Vec<Question>,
    /// All names of events that a request had. A second request must not take an answer for the first one that came twice.
    used: HashSet<String>,
    /// The answers for agents that wait for more, in the order in which they came, each with the number of its question.
    agents: HashMap<String, Vec<(usize, Content)>>,
}

struct Question {
    /// Its place among all requests of the run.
    number: usize,
    /// The name of the event with the answer. It is the id that a client sees.
    name: String,
    request: RequestInfo,
    /// The question of an agent. The other executors look at their answers themselves.
    content: Option<Content>,
    wait: Option<Step>,
}

/// What an answer from outside brings.
pub(super) enum Admitted {
    /// The answer goes to the executor that asked. The request stays open until the executor takes it.
    Executor(RequestInfo, Value),
    /// All answers for an agent are there.
    Agent(String, Vec<Message>),
    /// The answer does not fit, or the agent waits for more.
    Nothing,
}

impl Questions {
    pub(super) fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// The requests as a client sees them.
    pub(super) fn shown(&self) -> Vec<RequestInfo> {
        let shown = self.open.iter().map(|question| RequestInfo {
            request_id: question.name.clone(),
            ..question.request.clone()
        });
        shown.collect()
    }

    /// Adds a request of an executor, and gives the id for its answer.
    pub(super) fn ask(&mut self, request: RequestInfo) -> Result<String> {
        self.add(request, None)
    }

    /// Adds the requests in the answer of an agent, and gives them as a client sees them.
    pub(super) fn ask_all(
        &mut self,
        agent: &str,
        contents: Vec<Content>,
    ) -> Result<Vec<RequestInfo>> {
        let mut requests = Vec::new();
        for content in contents {
            let id = agent_question_id(&content);
            let id = id.ok_or_else(|| {
                invalid(format!(
                    "Agent executor '{agent}' returned a user input request without an id."
                ))
            })?;
            let request = RequestInfo {
                request_id: id.to_owned(),
                source_executor_id: agent.to_owned(),
                data: DataValue::new(content.clone()),
                response_type: Content::data_type(),
            };
            let request_id = self.add(request.clone(), Some(content))?;
            requests.push(RequestInfo {
                request_id,
                ..request
            });
        }
        Ok(requests)
    }

    fn add(&mut self, request: RequestInfo, content: Option<Content>) -> Result<String> {
        let id = &request.request_id;
        if id.is_empty() {
            return Err(invalid("A request needs an id, or nobody can answer it."));
        }
        if self
            .open
            .iter()
            .any(|question| question.request.request_id == *id)
        {
            return Err(invalid(
                "User input request id collides with an outstanding workflow request.",
            ));
        }
        let id = public_request_id(id);
        let mut name = id.clone();
        let mut number = 1_u32;
        // The scheduler compares the names of events without case.
        while !self.used.insert(name.to_lowercase()) {
            number += 1;
            name = format!("{id}#{number}");
        }
        self.open.push(Question {
            number: self.used.len(),
            name: name.clone(),
            request,
            content,
            wait: None,
        });
        Ok(name)
    }

    /// The events to wait for. A request keeps its wait until an answer comes.
    pub(super) fn waits(&mut self, replay: &Replay) -> Vec<Step> {
        let waits = self.open.iter_mut().map(|question| {
            let name = &question.name;
            let wait = question.wait.get_or_insert_with(|| replay.event(name));
            wait.clone()
        });
        waits.collect()
    }

    /// Looks at the event of the request at this place.
    pub(super) fn admit(&mut self, place: usize, answer: Option<&str>) -> Admitted {
        let Some(question) = self.open.get_mut(place) else {
            return Admitted::Nothing;
        };
        // After an answer that does not fit, the request waits for the next one.
        question.wait = None;
        let Ok(answer) = serde_json::from_str(answer.unwrap_or("null")) else {
            tracing::warn!(
                "a durable workflow got an answer that is not JSON, and the request stays open"
            );
            return Admitted::Nothing;
        };
        let Some(content) = &question.content else {
            return Admitted::Executor(question.request.clone(), answer);
        };
        let Some(reply) = reply(content, answer) else {
            tracing::warn!(
                "an answer does not fit the request of an agent, and the request stays open"
            );
            return Admitted::Nothing;
        };
        let (agent, number) = (question.request.source_executor_id.clone(), question.number);
        self.open.remove(place);
        let answers = self.agents.entry(agent.clone()).or_default();
        answers.push((number, reply));
        let is_of_agent = |question: &Question| {
            question.content.is_some() && question.request.source_executor_id == agent
        };
        if self.open.iter().any(is_of_agent) {
            return Admitted::Nothing;
        }
        let mut answers = self.agents.remove(&agent).unwrap_or_default();
        // The model service wants the results beside a call for a computer in the order of the calls.
        if answers
            .iter()
            .any(|(_, answer)| answer.as_computer_result().is_some())
        {
            answers.sort_by_key(|(number, _)| *number);
        }
        let answers = answers.into_iter().map(|(_, answer)| answer);
        let messages = agent_answer_messages(answers.collect());
        Admitted::Agent(agent, messages)
    }

    /// The executor took the answer.
    pub(super) fn close(&mut self, request: &str) {
        self.open
            .retain(|question| question.request.request_id != request);
    }
}

/// Makes the answer for an agent. `None`: it does not fit the question.
///
/// The answer comes from outside. So the call always comes from the question, and never from the answer.
fn reply(question: &Content, answer: Value) -> Option<Content> {
    // A decision must be there. A form without one is no refusal, and the person can answer again.
    let has_decision = answer.get("approved").is_some_and(Value::is_boolean);
    let answer = match answer {
        Value::String(text) => Content::text(text),
        other => serde_json::from_value(other).ok()?,
    };
    let call = match &question.kind {
        ContentKind::ApprovalRequest(request) => {
            let ContentKind::ApprovalResponse(response) = &answer.kind else {
                return None;
            };
            if response.id != request.id || !has_decision {
                return None;
            }
            let mut reply = question.to_approval_response(response.approved).ok()?;
            if let Some(reason) = answer.additional_properties.get("reason") {
                let properties = &mut reply.additional_properties;
                properties.insert("reason".to_owned(), reason.clone());
            }
            return Some(reply);
        }
        ContentKind::FunctionCall(call) => Some(&call.call_id),
        ContentKind::ComputerCall(call) => {
            let result = answer.as_computer_result()?;
            let asked = call.pending_safety_checks.iter().flatten();
            let seen = result.acknowledged_safety_checks.iter().flatten();
            let asked: HashSet<&str> = asked.map(|check| check.id.as_str()).collect();
            let seen: HashSet<&str> = seen.map(|check| check.id.as_str()).collect();
            // A person must confirm each check, and nothing else.
            return (result.call_id == call.call_id && asked == seen).then_some(answer);
        }
        _ => None,
    };
    match &answer.kind {
        // Only an open approval can have one.
        ContentKind::ApprovalResponse(_) => None,
        ContentKind::FunctionResult(result) if call.is_some_and(|id| *id != result.call_id) => None,
        _ => Some(answer),
    }
}

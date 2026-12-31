//! The questions of an agent to the outside, and their answers.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use agent_framework_core::Session;
use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, Error, ErrorContent, ErrorKind, FunctionResult, Message,
    Result, Role, SafetyCheck,
};

use super::memory::AgentMemory;
use super::turn::waits_for_computer;
use super::{AgentContext, AgentHost};
use crate::DataValue;

/// Marks the message about a call for a computer that nobody made.
const CANCELLED_COMPUTER_CALL: &str = "cancelled_computer_call";

fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::AgentInvalidResponse, text)
}

/// The id of a question. The answer comes back with it.
///
/// A question can also be a text, for example of an agent on another machine. A text has its id only in JSON.
fn id_of(question: &Content) -> Option<Cow<'_, str>> {
    let id = match &question.kind {
        ContentKind::ApprovalRequest(request) => Some(request.id.as_str()),
        ContentKind::ComputerCall(call) => Some(call.id.as_str()),
        ContentKind::ConsentRequest(request) => request.id.as_deref(),
        ContentKind::FunctionCall(call) => call.id.as_deref(),
        ContentKind::Other(other) => other.fields.get("id").and_then(|id| id.as_str()),
        _ if question.user_input_request => {
            let id = question.to_json().remove("id")?;
            return id
                .as_str()
                .filter(|id| !id.is_empty())
                .map(|id| id.to_owned().into());
        }
        _ => None,
    };
    id.filter(|id| !id.is_empty()).map(Cow::Borrowed)
}

/// Looks at an answer before the workflow takes it. Only the result of a computer has rules: a person must confirm each check.
pub(super) fn check(question: &DataValue, answer: &DataValue) -> Result<()> {
    let question = question.get::<Content>();
    let Some(call) = question.as_ref().and_then(Content::as_computer_call) else {
        return Ok(());
    };
    let answer = answer.get::<Content>();
    let result = answer.as_ref().and_then(Content::as_computer_result);
    let Some(result) = result.filter(|result| result.call_id == call.call_id) else {
        return Err(invalid(
            "Computer result must match its pending computer call ID.",
        ));
    };
    if ids(call.pending_safety_checks.as_ref()) == ids(result.acknowledged_safety_checks.as_ref()) {
        return Ok(());
    }
    Err(invalid(
        "Computer result must explicitly acknowledge exactly the pending safety checks.",
    ))
}

fn ids(checks: Option<&Vec<SafetyCheck>>) -> BTreeSet<&str> {
    let checks = checks.into_iter().flatten();
    checks.map(|check| check.id.as_str()).collect()
}

/// The calls of a batch in their order, and the results that are there already.
struct Batch {
    order: Vec<String>,
    results: Vec<Content>,
}

/// Local functions next to a call for a computer have run already. The model service wants the results of the whole batch together, in
/// the order of the calls, so the results wait too.
fn batch_with_computer(answer: &AgentResponse, ids: &HashSet<&str>) -> Result<Batch> {
    let asked = |content: &Content| {
        let id = id_of(content).filter(|_| content.user_input_request);
        id.is_some_and(|id| ids.contains(&*id))
    };
    let mut messages = answer.messages.iter().skip_while(|message| {
        let mut contents = message.contents.iter();
        !contents.any(|content| waits_for_computer(content) && asked(content))
    });
    let contents: Vec<&Content> = messages.by_ref().flat_map(|one| &one.contents).collect();
    if contents.is_empty() {
        return Err(invalid(
            "Pending computer call is absent from the final response.",
        ));
    }
    let mut results: HashMap<&str, VecDeque<&Content>> = HashMap::new();
    for content in &contents {
        if let Some(result) = content.as_function_result() {
            let same_call = results.entry(&result.call_id).or_default();
            same_call.push_back(content);
        }
    }
    let mut batch = Batch {
        order: Vec::new(),
        results: Vec::new(),
    };
    for content in contents {
        let Some(id) = id_of(content) else {
            continue;
        };
        if asked(content) {
            batch.order.push(id.into_owned());
            continue;
        }
        let call = content.as_function_call();
        let call = call.filter(|call| !call.informational_only && !call.call_id.is_empty());
        let result = call
            .and_then(|call| results.get_mut(call.call_id.as_str()))
            .and_then(VecDeque::pop_front);
        if let Some(result) = result {
            batch.order.push(id.into_owned());
            batch.results.push(result.clone());
        }
    }
    let known: HashSet<&str> = batch.order.iter().map(String::as_str).collect();
    if known.len() != batch.order.len() || !known.is_superset(ids) {
        return Err(invalid(
            "Computer batch has missing or duplicate call occurrence IDs.",
        ));
    }
    Ok(batch)
}

impl AgentMemory {
    /// Puts an answer at the place of its call.
    fn queue(&mut self, id: &str, answer: Content) -> Result<()> {
        if self.order.is_empty() {
            self.answers.push(answer);
            return Ok(());
        }
        let Some(index) = self.order.iter().position(|one| one == id) else {
            return Err(invalid(
                "Response request ID is absent from the pending request order.",
            ));
        };
        let earlier = self.order.iter().take(index);
        let place = earlier.filter(|id| !self.requests.contains_key(*id));
        let place = place.count().min(self.answers.len());
        self.answers.insert(place, answer);
        Ok(())
    }
}

impl AgentHost {
    /// Asks the outside what the agent wants to know.
    pub(super) fn register(
        &self,
        questions: &[Content],
        answer: &AgentResponse,
        ctx: &AgentContext,
    ) -> Result<()> {
        let has_computer = questions.iter().any(waits_for_computer);
        let mut memory = self.0.memory();
        let mut seen: HashSet<String> = memory.order.iter().cloned().collect();
        let mut named = Vec::with_capacity(questions.len());
        for question in questions {
            let id = id_of(question)
                .ok_or_else(|| invalid("User input requests must have non-empty IDs."))?;
            let id = id.into_owned();
            if !seen.insert(id.clone()) || ctx.is_open_request(&id) {
                return Err(invalid(format!("Duplicate user input request ID: {id}")));
            }
            named.push((id, question));
        }
        let batch = if has_computer {
            batch_with_computer(answer, &named.iter().map(|(id, _)| id.as_str()).collect())?
        } else {
            Batch {
                order: named.iter().map(|(id, _)| id.clone()).collect(),
                results: Vec::new(),
            }
        };
        memory.order.extend(batch.order);
        memory.answers.extend(batch.results);
        for (id, question) in named {
            ctx.ask_with_id::<Content, Content>(&id, question.clone());
            memory.requests.insert(id, question.clone());
        }
        Ok(())
    }

    /// Takes an answer. The agent goes on when all its questions have one.
    pub(super) async fn answer(
        &self,
        question: &Content,
        answer: Content,
        ctx: &AgentContext,
    ) -> Result<()> {
        let is_done = {
            let mut memory = self.0.memory();
            let id = id_of(question).filter(|id| memory.requests.remove(&**id).is_some());
            let id =
                id.ok_or_else(|| invalid("Response must match a pending user input request ID."))?;
            memory.queue(&id, answer)?;
            memory.requests.is_empty()
        };
        if is_done {
            self.resume(ctx).await?;
        }
        Ok(())
    }

    /// Nobody will answer a question. The agent learns it, but a call for a computer without a screen cannot go on.
    pub(super) async fn cancel(&self, id: &str, ctx: &AgentContext) -> Result<()> {
        let is_done = {
            let mut memory = self.0.memory();
            let question = memory.requests.remove(id);
            if let Some(answer) = question
                .map(|question| refusal(&question))
                .transpose()?
                .flatten()
            {
                memory.queue(id, answer)?;
            }
            memory.requests.is_empty()
        };
        if is_done {
            self.resume(ctx).await?;
        }
        Ok(())
    }

    /// Gives the agent the answers to all its questions.
    async fn resume(&self, ctx: &AgentContext) -> Result<()> {
        let ended = {
            let mut memory = self.0.memory();
            if memory.answers.is_empty() {
                return Ok(());
            }
            memory.order.clear();
            let answers = std::mem::take(&mut memory.answers);
            let is_cancelled = answers.iter().any(is_cancelled_computer_call);
            let messages = messages(answers);
            if is_cancelled {
                memory.cache.clear();
                memory.conversation.extend(messages.iter().cloned());
                // The service would wait for the screen forever, so the agent starts a new conversation.
                memory.session = Session::new();
                Some(messages)
            } else {
                memory.cache = messages;
                None
            }
        };
        if let Some(messages) = ended {
            ctx.output(AgentResponse::new(messages));
            return Ok(());
        }
        self.take_turn(ctx).await
    }
}

fn is_cancelled_computer_call(content: &Content) -> bool {
    let mark = content.additional_properties.get(CANCELLED_COMPUTER_CALL);
    content.as_error().is_some() && mark == Some(&true.into())
}

/// Joins answers that stand next to each other and have the same role.
fn messages(answers: Vec<Content>) -> Vec<Message> {
    let mut messages: Vec<Message> = Vec::new();
    for answer in answers {
        let role = match &answer.kind {
            ContentKind::FunctionResult(_) | ContentKind::ComputerResult(_) => Role::TOOL,
            ContentKind::Error(_) => Role::ASSISTANT,
            _ => Role::USER,
        };
        match messages.last_mut().filter(|last| last.role == role) {
            Some(last) => last.contents.push(answer),
            None => messages.push(Message::new(role, vec![answer])),
        }
    }
    messages
}

/// What the agent gets in place of an answer.
fn refusal(question: &Content) -> Result<Option<Content>> {
    Ok(match &question.kind {
        ContentKind::ApprovalRequest(_) => Some(question.to_approval_response(false)?),
        ContentKind::FunctionCall(call) => {
            let text = Content::text("Error: Tool call was cancelled.");
            let mut result = FunctionResult::new(&call.call_id, vec![text]);
            result.id.clone_from(&call.id);
            let mut result = Content::from(result);
            let properties = &mut result.additional_properties;
            properties.insert("cancelled".to_owned(), true.into());
            Some(result)
        }
        ContentKind::ComputerCall(call) => {
            let text = format!(
                "Computer call {} was cancelled without a result.",
                call.call_id
            );
            let mut error = Content::from(ErrorContent {
                message: Some(text),
                ..ErrorContent::default()
            });
            let properties = &mut error.additional_properties;
            properties.insert(CANCELLED_COMPUTER_CALL.to_owned(), true.into());
            Some(error)
        }
        _ => None,
    })
}

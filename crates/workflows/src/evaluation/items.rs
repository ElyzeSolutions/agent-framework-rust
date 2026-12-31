//! Finds questions and answers in the events of a workflow.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Message, Result, Role};
use agent_framework_evaluation::EvalItem;
use serde_json::Value;

use crate::{
    AgentExecutorRequest, AgentExecutorResponse, DataValue, Workflow, WorkflowData, WorkflowEvent,
};

/// One item for each answer of each agent in a workflow, by the id of its executor.
///
/// The question of an item is what persons said in the conversation of the agent. The workflow says which tools an agent has, when the
/// answer does not. Executors that only move messages, for example `_name`, `input-conversation` or `end`, have no items. Agents inside
/// of a sub-workflow have none here: evaluate that workflow alone.
///
/// # Errors
///
/// The record of the tools in an answer is damaged, or a called tool had more than one schema.
pub fn agent_items(
    events: &[WorkflowEvent],
    workflow: Option<&Workflow>,
) -> Result<BTreeMap<String, Vec<EvalItem>>> {
    let mut invoked: BTreeMap<&str, &DataValue> = BTreeMap::new();
    let mut items: BTreeMap<String, Vec<EvalItem>> = BTreeMap::new();
    for event in events {
        let (id, data) = match event {
            WorkflowEvent::ExecutorInvoked { executor_id, data } => {
                invoked.insert(executor_id, data);
                continue;
            }
            WorkflowEvent::ExecutorCompleted { executor_id, data } => (executor_id, data),
            _ => continue,
        };
        if is_internal(id) {
            continue;
        }
        let Some(done) = data.iter().find_map(typed::<AgentExecutorResponse>) else {
            continue;
        };
        let answer = &done.agent_response;
        let question = if done.full_conversation.is_empty() {
            invoked.get(&**id).map(|data| question(data))
        } else {
            Some(asked(&done))
        };
        let Some(question) = question else { continue };
        let executor = workflow.and_then(|workflow| workflow.graph().executor(id));
        let agent = executor.and_then(|executor| executor.agent());
        let item = EvalItem::from_answer(question, answer);
        let item = item.with_tools_of(answer, agent.map(Arc::as_ref))?;
        items.entry(id.to_string()).or_default().push(item);
    }
    Ok(items)
}

/// The item for the last output of a workflow. The question is the first message that an executor got. Without an output, there is no
/// item.
///
/// The question of a run that only continued is the message that it continued with.
///
/// # Errors
///
/// The updates of a streamed answer do not fit together, or the record of the tools in the answer is damaged.
pub fn overall_item(events: &[WorkflowEvent]) -> Result<Option<EvalItem>> {
    let mut invoked = events.iter().filter_map(|event| match event {
        WorkflowEvent::ExecutorInvoked { data, .. } => Some(data),
        _ => None,
    });
    let question = invoked.next().map_or_else(nobody_asked, question);
    overall(question, events)
}

/// The same with a question that is known.
pub(super) fn overall(
    question: Vec<Message>,
    events: &[WorkflowEvent],
) -> Result<Option<EvalItem>> {
    let Some(answer) = last_answer(events)? else {
        return Ok(None);
    };
    let item = EvalItem::from_answer(question, &answer);
    item.with_tools_of(&answer, None).map(Some)
}

/// Executors of the framework that only move messages.
fn is_internal(id: &str) -> bool {
    let names = ["input-conversation", "end-conversation", "end"];
    id.starts_with('_') || names.iter().any(|name| id.eq_ignore_ascii_case(name))
}

/// The value, when the program or a checkpoint says that it has this type. Other JSON can look the same by chance.
fn typed<T: WorkflowData>(data: &DataValue) -> Option<T> {
    (*data.data_type() == T::data_type())
        .then(|| data.get())
        .flatten()
}

/// What persons said before the answer of an agent. When nobody said something, all messages before the answer.
fn asked(done: &AgentExecutorResponse) -> Vec<Message> {
    let all = &done.full_conversation;
    let people = from_people(all);
    if !people.is_empty() {
        return people;
    }
    // The conversation ends with the answer, and the item gets the answer from there already.
    let answer = &done.agent_response.messages;
    let before = all.strip_suffix(answer.as_slice()).unwrap_or(all);
    if before.is_empty() {
        nobody_asked()
    } else {
        before.to_vec()
    }
}

fn from_people(messages: &[Message]) -> Vec<Message> {
    let people = messages.iter().filter(|one| one.role == Role::USER);
    people.cloned().collect()
}

/// The answer still needs a turn to belong to.
fn nobody_asked() -> Vec<Message> {
    vec![Message::user("")]
}

/// Reads the message that an executor got as a question.
pub(super) fn question(data: &DataValue) -> Vec<Message> {
    let messages = typed::<Vec<Message>>(data)
        .or_else(|| typed::<Message>(data).map(|message| vec![message]))
        .or_else(|| typed::<AgentExecutorRequest>(data).map(|request| request.messages));
    match messages.map(|messages| from_people(&messages)) {
        Some(people) if people.is_empty() => nobody_asked(),
        Some(people) => people,
        None => vec![Message::user(text(data))],
    }
}

/// A text as it is, texts with a space between them, and anything else as JSON.
fn text(data: &DataValue) -> String {
    match data.to_json().unwrap_or_default() {
        Value::Null => String::new(),
        Value::String(text) => text,
        Value::Array(list) if list.iter().all(Value::is_string) => {
            let texts: Vec<_> = list.iter().filter_map(Value::as_str).collect();
            texts.join(" ")
        }
        other => other.to_string(),
    }
}

fn last_answer(events: &[WorkflowEvent]) -> Result<Option<AgentResponse>> {
    let mut outputs = events.iter().rev().filter_map(|event| match event {
        WorkflowEvent::Output { executor_id, data } => Some((executor_id, data)),
        _ => None,
    });
    let Some((id, data)) = outputs.next() else {
        return Ok(None);
    };
    if let Some(answer) = typed::<AgentResponse>(data) {
        return Ok(Some(answer));
    }
    if let Some(last) = typed::<AgentResponseUpdate>(data) {
        // A streamed agent yields its answer in parts. Parts of other executors can stand between them.
        let answer_id = last.response_id.clone();
        let same = outputs.filter(|(other, _)| *other == id);
        let before = same
            .map_while(|(_, data)| typed::<AgentResponseUpdate>(data))
            .take_while(|update| update.response_id == answer_id);
        let mut updates = vec![last];
        updates.extend(before);
        updates.reverse();
        return AgentResponse::from_updates(updates).map(Some);
    }
    let messages = match typed::<Vec<Message>>(data) {
        // An output can be the whole conversation. The question has its own place.
        Some(mut messages) => {
            messages.retain(|one| one.role != Role::USER && one.role != Role::SYSTEM);
            messages
        }
        None => vec![typed::<Message>(data).unwrap_or_else(|| Message::assistant(text(data)))],
    };
    Ok(Some(AgentResponse::new(messages)))
}

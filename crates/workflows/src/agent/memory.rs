//! What an agent executor keeps between its runs and in a checkpoint.

use std::collections::{BTreeMap, HashSet};

use agent_framework_core::Session;
use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Message, Result};
use serde::de::DeserializeOwned;
use serde_json::Value;

const CACHE: &str = "cache";
const CONVERSATION: &str = "full_conversation";
const SESSION: &str = "agent_session";
const REQUESTS: &str = "pending_agent_requests";
const ANSWERS: &str = "pending_responses_to_agent";
const ORDER: &str = "pending_request_order";

/// The memory of one agent executor.
#[derive(Default)]
pub(super) struct AgentMemory {
    /// The messages that the agent has not got yet.
    pub(super) cache: Vec<Message>,
    /// The messages of the last run and the answer.
    pub(super) conversation: Vec<Message>,
    pub(super) session: Session,
    /// The open questions of the agent, by their id.
    pub(super) requests: BTreeMap<String, Content>,
    /// The answers so far, in the order of the calls.
    pub(super) answers: Vec<Content>,
    /// The ids of all calls of the batch, open or not, in the order in which the model made them.
    pub(super) order: Vec<String>,
}

impl AgentMemory {
    pub(super) fn new(session: Session) -> Self {
        Self {
            session,
            ..Self::default()
        }
    }

    pub(super) fn save(&self) -> Result<JsonMap> {
        let fields = [
            (CACHE, serde_json::to_value(&self.cache)?),
            (CONVERSATION, serde_json::to_value(&self.conversation)?),
            (SESSION, serde_json::to_value(&self.session)?),
            (REQUESTS, serde_json::to_value(&self.requests)?),
            (ANSWERS, serde_json::to_value(&self.answers)?),
            (ORDER, serde_json::to_value(&self.order)?),
        ];
        let fields = fields.into_iter();
        Ok(fields
            .map(|(name, value)| (name.to_owned(), value))
            .collect())
    }

    /// Reads a saved memory. A missing field is empty, and an unknown one does not matter.
    pub(super) fn restore(mut state: JsonMap) -> Result<Self> {
        let cache = list(&mut state, CACHE, "a message")?;
        let conversation = list(&mut state, CONVERSATION, "a message")?;
        let answers: Vec<Content> = list(&mut state, ANSWERS, "a content")?.unwrap_or_default();
        let requests = requests(&mut state)?;
        let order = order(&mut state, &requests, answers.len())?;
        Ok(Self {
            cache: cache.unwrap_or_default(),
            conversation: conversation.unwrap_or_default(),
            session: session(&mut state)?,
            requests,
            answers,
            order,
        })
    }
}

fn wrong(field: &str, problem: impl std::fmt::Display) -> Error {
    let text = format!("AgentExecutor checkpoint field '{field}' {problem}");
    Error::new(ErrorKind::WorkflowCheckpoint, text)
}

/// The name of the type of a JSON value.
const fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

fn take(state: &mut JsonMap, field: &str) -> Option<Value> {
    state.remove(field).filter(|value| !value.is_null())
}

fn list<T: DeserializeOwned>(
    state: &mut JsonMap,
    field: &str,
    item_name: &str,
) -> Result<Option<Vec<T>>> {
    let items = match take(state, field) {
        None => return Ok(None),
        Some(Value::Array(items)) => items,
        Some(other) => {
            return Err(wrong(
                field,
                format!("must be a list, got {}.", kind(&other)),
            ));
        }
    };
    let items = items.into_iter().enumerate().map(|(index, item)| {
        serde_json::from_value(item).map_err(|error| {
            let text = format!(
                "AgentExecutor checkpoint field '{field}'[{index}] must be {item_name}: {error}"
            );
            Error::new(ErrorKind::WorkflowCheckpoint, text).with_source(error)
        })
    });
    items.collect::<Result<_>>().map(Some)
}

fn requests(state: &mut JsonMap) -> Result<BTreeMap<String, Content>> {
    let requests = match take(state, REQUESTS) {
        None => return Ok(BTreeMap::new()),
        Some(Value::Object(requests)) => requests,
        Some(other) => {
            let problem = format!("must be an object, got {}.", kind(&other));
            return Err(wrong(REQUESTS, problem));
        }
    };
    let requests = requests.into_iter().map(|(id, request)| {
        let request = serde_json::from_value(request).map_err(|error| {
            let field = format!("{REQUESTS}['{id}']");
            wrong(&field, format!("must be a content: {error}")).with_source(error)
        })?;
        Ok((id, request))
    });
    requests.collect()
}

fn order(
    state: &mut JsonMap,
    requests: &BTreeMap<String, Content>,
    answers: usize,
) -> Result<Vec<String>> {
    let Some(order) = list::<String>(state, ORDER, "a text")? else {
        if answers > 0 && (answers > 1 || !requests.is_empty()) {
            let text = format!(
                "AgentExecutor checkpoint is missing '{ORDER}' for a partially resolved batch; restore a checkpoint from before the \
                 batch to preserve response order."
            );
            return Err(Error::new(ErrorKind::WorkflowCheckpoint, text));
        }
        return Ok(requests.keys().cloned().collect());
    };
    let known: HashSet<&String> = order.iter().collect();
    if known.len() != order.len() {
        return Err(wrong(ORDER, "has duplicate IDs."));
    }
    if !requests.keys().all(|id| known.contains(id)) {
        return Err(wrong(ORDER, "must include every pending request ID."));
    }
    Ok(order)
}

fn session(state: &mut JsonMap) -> Result<Session> {
    let fields = match take(state, SESSION) {
        None => return Ok(Session::new()),
        Some(Value::Object(fields)) => fields,
        Some(other) => {
            let problem = format!("must be an object, got {}.", kind(&other));
            return Err(wrong(SESSION, problem));
        }
    };
    let expect = |field: &str, fits: fn(&Value) -> bool, name: &str| {
        let value = fields.get(field).unwrap_or(&Value::Null);
        if fits(value) {
            return Ok(());
        }
        let problem = format!("must be {name}, got {}.", kind(value));
        Err(wrong(&format!("{SESSION}.{field}"), problem))
    };
    expect("session_id", Value::is_string, "a text")?;
    let is_map = |value: &Value| value.is_object() || value.is_null();
    expect("state", is_map, "an object")?;
    let is_id = |value: &Value| value.is_string() || value.is_object() || value.is_null();
    expect("service_session_id", is_id, "a text or an object")?;
    serde_json::from_value(Value::Object(fields)).map_err(|error| {
        wrong(SESSION, format!("could not be restored: {error}")).with_source(error)
    })
}

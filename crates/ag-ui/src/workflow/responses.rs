//! Answers of a client to the questions of a workflow.
//!
//! The answer is JSON of a stranger. Here it gets the type that the executor waits for, and a wrong answer is refused before
//! anything runs.

use std::collections::BTreeMap;

use agent_framework_core::types::{
    Arguments, Content, ContentKind, FunctionCall, JsonMap, Message, Role,
};
use agent_framework_workflows::{DataType, DataValue, RequestInfo, Workflow, WorkflowData};
use serde_json::Value;

use super::requests::asked_approval;
use crate::emit::{is_hosted, is_recorded};
use crate::json::{first, written};
use crate::messages::Sourced;
use crate::resume::ResumeProblem;
use crate::run::payload::{self, Editing};

const WRONG: &str = "WORKFLOW_RESUME_INVALID_RESPONSE";

/// The most fields of one answer that are tried in another form.
const MOST_FIELDS: usize = 4;

/// Reads the answer of a client to a request. `None` when the workflow cannot take it.
///
/// - A text that is JSON is read as JSON, except where the workflow waits for a text.
/// - A message can have the form of the protocol, `{"role": "user", "content": "Hello"}`, or be only a text.
/// - An approval can be only the decision, `{"approved": true}`, with `editedArgs` for changed arguments. In every other form it must
///   have the id, the tool and the arguments of the question.
///
/// Use it when a program takes such an answer on another way than [`AgUiWorkflow`](crate::AgUiWorkflow).
#[must_use]
pub fn workflow_response(
    workflow: &Workflow,
    request: &RequestInfo,
    answer: &Value,
) -> Option<DataValue> {
    let is_good = |answer: &DataValue| workflow.try_answer(request, answer).is_ok();
    if asked_approval(request).is_some() {
        return read_decision(request, answer)
            .ok()
            .map(DataValue::new)
            .filter(is_good);
    }
    read(&request.response_type, answer, &is_good).filter(is_good)
}

type IsGood<'a> = &'a dyn Fn(&DataValue) -> bool;

fn read(wanted: &DataType, answer: &Value, is_good: IsGood) -> Option<DataValue> {
    let parsed = parsed(answer);
    let typed = |value: Value| DataValue::typed_json(wanted.clone(), value);
    // A single message is no record of the program: `read_message` looks at it.
    let is_record = match wanted {
        DataType::Map(_) => true,
        DataType::List(item) => **item != Message::data_type(),
        _ => false,
    };
    if is_record && has_foreign_message(&parsed) {
        return None;
    }
    match wanted {
        DataType::Any => Some(DataValue::json(parsed)),
        DataType::Map(_) => parsed.is_object().then(|| typed(parsed)),
        DataType::List(item) => {
            let Value::Array(items) = parsed else {
                return None;
            };
            if **item == Message::data_type() {
                let messages: Option<Vec<_>> = items.iter().map(read_message).collect();
                return messages.map(DataValue::new);
            }
            if **item == Content::data_type() {
                let contents: Option<Vec<_>> = items.iter().map(read_content).collect();
                return contents.map(DataValue::new);
            }
            Some(typed(items.into()))
        }
        DataType::OneOf(members) => members
            .iter()
            .filter_map(|member| read(member, answer, is_good))
            .find(is_good),
        DataType::Named(name) => match name.as_ref() {
            "null" => parsed.is_null().then(|| typed(parsed)),
            "string" => Some(DataValue::new(match answer {
                Value::String(text) => text.clone(),
                other => written(other),
            })),
            "boolean" => parsed.is_boolean().then(|| typed(parsed)),
            "integer" => (parsed.is_i64() || parsed.is_u64()).then(|| typed(parsed)),
            "number" => parsed.is_number().then(|| typed(parsed)),
            "message" => read_message(&parsed).map(DataValue::new),
            "content" => read_content(&parsed).map(DataValue::new),
            _ => read_named(wanted, parsed, is_good),
        },
        _ => Some(typed(parsed)),
    }
}

/// Is there a message in this record that the person cannot have written: an instruction, words of the model, or a call or a result of a
/// tool? A record of the program can give its messages to an agent, so it is refused as a whole.
///
/// A record can have a field `role` of its own. Only together with the content of a message it counts.
fn has_foreign_message(value: &Value) -> bool {
    let fields = match value {
        Value::Object(fields) => fields,
        Value::Array(items) => return items.iter().any(has_foreign_message),
        _ => return false,
    };
    let mut parts = ["contents", "content"]
        .iter()
        .filter_map(|name| fields.get(*name))
        .peekable();
    let role = fields.get("role").and_then(Value::as_str);
    let has_role = parts.peek().is_some()
        && matches!(role, Some("system" | "developer" | "assistant" | "tool"));
    let is_call = |part: &Value| {
        let kind = part.get("type").and_then(Value::as_str);
        matches!(kind, Some("function_call" | "function_result"))
    };
    let has_call = parts.any(|parts| {
        parts
            .as_array()
            .is_some_and(|parts| parts.iter().any(is_call))
    });
    if has_role || has_call {
        tracing::warn!(
            "an answer of a client with a message that is not from a person was refused"
        );
        return true;
    }
    fields.values().any(has_foreign_message)
}

/// A text that is JSON becomes this JSON. All others stay.
fn parsed(value: &Value) -> Value {
    let text = value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let read = text.and_then(|text| serde_json::from_str(text).ok());
    read.unwrap_or_else(|| value.clone())
}

/// A type of the program. Nobody knows here which of its fields are messages. So the answer is tried as it is, and then with
/// the fields that look like messages of the protocol in the form of the framework, as few as possible.
///
/// A message in the form of the protocol can also be read as it is, but then its text is lost. So a field that takes only
/// messages gets the form of the framework too.
fn read_named(wanted: &DataType, answer: Value, is_good: IsGood) -> Option<DataValue> {
    if has_foreign_message(&answer) {
        return None;
    }
    let typed = |value: Value| DataValue::typed_json(wanted.clone(), value);
    let Value::Object(fields) = answer else {
        return Some(typed(answer)).filter(is_good);
    };
    let other_forms: Vec<(String, Value)> = fields
        .iter()
        .filter_map(|(name, value)| Some((name.clone(), as_messages(value)?)))
        .collect();
    let is_read = |fields: &JsonMap| is_good(&typed(fields.clone().into()));
    let with = |is_chosen: &dyn Fn(usize) -> bool| {
        let mut fields = fields.clone();
        for (place, (name, value)) in other_forms.iter().enumerate() {
            if is_chosen(place) {
                fields.insert(name.clone(), value.clone());
            }
        }
        Some(fields).filter(is_read)
    };
    let mut found = if other_forms.len() > MOST_FIELDS {
        with(&|_| false).or_else(|| with(&|_| true))?
    } else {
        // Each number is a choice: its bits are the chosen fields.
        let mut choices: Vec<usize> = (0..1 << other_forms.len()).collect();
        choices.sort_by_key(|choice| choice.count_ones());
        choices
            .into_iter()
            .find_map(|choice| with(&|place| choice & (1 << place) != 0))?
    };
    for (name, message) in other_forms {
        let Some(probe) = found.get(&name).and_then(only_no_message) else {
            continue;
        };
        let mut trial = found.clone();
        trial.insert(name.clone(), probe);
        if is_read(&trial) {
            continue;
        }
        trial.insert(name, message);
        if is_read(&trial) {
            found = trial;
        }
    }
    Some(typed(found.into()))
}

/// The value with a field `contents` that no message can have. A type that is no message takes it as it takes the value.
/// `None` when the value has no text in the form of the protocol.
fn only_no_message(value: &Value) -> Option<Value> {
    match value {
        Value::Object(fields) => {
            if !fields.contains_key("content") || fields.contains_key("contents") {
                return None;
            }
            let mut fields = fields.clone();
            fields.insert("contents".to_owned(), Value::Bool(false));
            Some(fields.into())
        }
        Value::Array(items) => {
            let changed = items.iter().map(only_no_message);
            let mut has_probe = false;
            let items = changed.zip(items).map(|(probe, item)| {
                has_probe |= probe.is_some();
                probe.unwrap_or_else(|| item.clone())
            });
            let items: Vec<_> = items.collect();
            has_probe.then(|| items.into())
        }
        _ => None,
    }
}

/// A field in the form of the framework, when it can be a message or a list of messages.
fn as_messages(value: &Value) -> Option<Value> {
    let one = |value: &Value| serde_json::to_value(read_message(value)?).ok();
    match value {
        Value::String(_) | Value::Object(_) => one(value),
        Value::Array(items) if !items.is_empty() => items.iter().map(one).collect(),
        _ => None,
    }
}

/// Reads a message in the form of the protocol or of the framework. A text is a message of the person.
///
/// An answer gives no instructions: the roles `system` and `developer` are refused.
fn read_message(value: &Value) -> Option<Message> {
    let fields = match parsed(value) {
        Value::String(text) => return Some(Message::new(Role::USER, vec![Content::text(text)])),
        Value::Object(fields) => fields,
        _ => return None,
    };
    let text = |names: &[&str]| first(&fields, names)?.as_str().map(str::to_owned);
    let role = text(&["role"]).unwrap_or_else(|| Role::USER.as_str().to_owned());
    let role = Role::from(role);
    if role == Role::SYSTEM || role == Role::DEVELOPER {
        tracing::warn!("an answer of a client with instructions for the model was refused");
        return None;
    }
    let contents = ["contents", "content"]
        .iter()
        .find_map(|name| fields.get(*name).filter(|value| !value.is_null()));
    let contents = match contents {
        None => vec![Content::text("")],
        Some(Value::Array(items)) => items.iter().map(read_part).collect::<Option<_>>()?,
        Some(one) => vec![read_part(one)?],
    };
    let mut message = Message::new(role, contents);
    message.author_name = text(&["author_name", "authorName"]);
    message.message_id = text(&["message_id", "messageId"]);
    Some(message)
}

/// One part of a message. A text can stand in `content` in place of `text`.
fn read_part(part: &Value) -> Option<Content> {
    match part {
        Value::String(text) => Some(Content::text(text.as_str())),
        Value::Object(fields) => {
            if fields.get("type").is_some_and(|kind| kind == "text")
                && let Some(text) = ["text", "content"]
                    .iter()
                    .find_map(|name| fields.get(*name)?.as_str())
            {
                return Some(Content::text(text));
            }
            Content::from_json(fields.clone()).ok()
        }
        _ => None,
    }
}

fn read_content(value: &Value) -> Option<Content> {
    let Value::Object(mut fields) = parsed(value) else {
        return None;
    };
    let is_decision = ["approved", "id", "function_call"]
        .iter()
        .all(|name| fields.contains_key(*name));
    if is_decision {
        fields
            .entry("type")
            .or_insert_with(|| "function_approval_response".into());
    }
    Content::from_json(fields).ok()
}

/// The property of a decision that is valid for later calls too. An agent that takes such decisions has the middleware for it.
const STANDING: &str = "tool_approval";

/// Why a decision is refused.
enum Wrong {
    /// It is no decision at all.
    Form,
    /// It is a decision about something else.
    Question,
}

/// Reads the decision about a call. The question of the server counts: the id, the tool and the arguments must be the same,
/// and only the short form can change arguments.
fn read_decision(request: &RequestInfo, answer: &Value) -> Result<Content, Wrong> {
    let question = asked_approval(request).ok_or(Wrong::Form)?;
    let asked = question.as_approval_request().ok_or(Wrong::Form)?;
    let call = asked.function_call.as_function_call();
    let candidate = parsed(answer);
    let is_short = |fields: &JsonMap| {
        let names = ["type", "id", "function_call"];
        !names.iter().any(|name| fields.contains_key(*name))
    };
    let decision = match &candidate {
        Value::Object(fields) if is_short(fields) => {
            let original = call.map_or_default(FunctionCall::arguments_map);
            let forced: Vec<_> = question.forced_arguments().map(str::to_owned).collect();
            let about = payload::Asked {
                id: &request.request_id,
                arguments: &payload::canonical(&original),
                forced: &forced,
                editing: if call.is_none() || is_hosted(&asked.function_call) {
                    Editing::Hosted
                } else if is_recorded(&asked.function_call) {
                    Editing::Recorded
                } else {
                    Editing::Person
                },
            };
            let said = payload::read(&candidate, &about);
            let said = said.map_err(|_| Wrong::Form)?;
            let mut decision = answer_to(&question, said.is_yes, None)?;
            if said.arguments != original {
                change_arguments(&mut decision, said.arguments);
            }
            if asked.id != request.request_id {
                return Err(Wrong::Question);
            }
            return Ok(decision);
        }
        _ => read_content(&candidate).ok_or(Wrong::Form)?,
    };
    let said = decision.as_approval_response().ok_or(Wrong::Question)?;
    let said_call = said.function_call.as_deref();
    let said_call = said_call.and_then(Content::as_function_call);
    // The person sends the call back as they saw it.
    let shown = question.shown_call();
    let shown = shown.as_deref().and_then(Content::as_function_call);
    let is_same_call = match (shown, said_call) {
        (Some(asked), Some(said)) => {
            let text = |arguments: JsonMap| payload::canonical(&arguments);
            asked.name == said.name && text(asked.arguments_map()) == text(said.arguments_map())
        }
        // A call of a server at the model service.
        (None, None) => said.function_call.as_deref() == Some(&*asked.function_call),
        _ => false,
    };
    let is_same = said.id == request.request_id && is_same_call;
    if !is_same {
        return Err(Wrong::Question);
    }
    // The question has more facts than the answer, and nobody can have changed them.
    let standing = decision.additional_properties.get(STANDING);
    answer_to(&question, said.approved, standing)
}

/// The answer to a question of the server. `standing` says that a yes counts for later calls too. Only a person can say it, so one in the
/// question does not count.
fn answer_to(question: &Content, is_yes: bool, standing: Option<&Value>) -> Result<Content, Wrong> {
    let answer = question.to_approval_response(is_yes);
    let mut answer = answer.map_err(|_| Wrong::Form)?;
    answer.additional_properties.remove(STANDING);
    if let (true, Some(standing)) = (is_yes, standing) {
        answer = answer.with_property(STANDING, standing.clone());
    }
    Ok(answer)
}

fn change_arguments(decision: &mut Content, arguments: JsonMap) {
    if let ContentKind::ApprovalResponse(response) = &mut decision.kind
        && let Some(call) = response.function_call.as_deref_mut()
        && let ContentKind::FunctionCall(call) = &mut call.kind
    {
        call.arguments = Some(Arguments::Map(arguments));
    }
}

/// Is there a result of a call or a decision in these messages? Both answer something that the server asked.
pub(super) fn has_answer(messages: &[Sourced<Message>]) -> bool {
    let mut contents = messages.iter().flat_map(|read| &read.message.contents);
    contents.any(|content| {
        let result = content.as_function_result().map(|it| &it.call_id);
        let decision = content.as_approval_response().map(|it| &it.id);
        result.or(decision).is_some_and(|id| !id.is_empty())
    })
}

/// Gives each answer the type of its question. One wrong answer refuses all of them.
pub(super) fn read_all(
    workflow: &Workflow,
    open: &BTreeMap<String, RequestInfo>,
    answers: BTreeMap<String, Value>,
) -> Result<Vec<(String, DataValue)>, ResumeProblem> {
    let problem = |id: &str, rest: String| ResumeProblem {
        message: format!("Workflow resume for interruptId '{id}' does not match {rest}."),
        code: WRONG,
    };
    let mut read = Vec::with_capacity(answers.len());
    for (id, answer) in answers {
        let Some(request) = open.get(&id) else {
            return Err(ResumeProblem {
                message: format!("No pending interrupt found for resume interruptId '{id}'."),
                code: super::NOT_FOUND,
            });
        };
        let Some(value) = workflow_response(workflow, request, &answer) else {
            let is_other = asked_approval(request).is_some()
                && matches!(read_decision(request, &answer), Err(Wrong::Question));
            let rest = if is_other {
                "pending approval request".to_owned()
            } else {
                format!("expected response type {}", request.response_type)
            };
            return Err(problem(&id, rest));
        };
        read.push((id, value));
    }
    Ok(read)
}

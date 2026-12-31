//! Turns the items of the protocol into messages for the agent.
//!
//! An item comes from the caller or from the store. A question of the agent is only a name here: its call always comes from the session.

mod approval;
mod computer;
mod parts;
mod same_json;
mod tools;

use std::collections::BTreeMap;

use agent_framework_core::Session;
use agent_framework_core::types::{Content, ContentKind, JsonMap, Message, Role};
use serde_json::Value;

pub(crate) use approval::{approval_id, encode_approval_id};
pub(crate) use computer::result as computer_result;
pub(crate) use parts::{check_file_size, input_part};

use crate::failure::{Failure, Result};

/// The text of a field. An empty text counts.
pub(crate) fn text<'a>(item: &'a JsonMap, key: &str) -> Option<&'a str> {
    item.get(key)?.as_str()
}

/// The text of a field that is not empty.
pub(crate) fn filled<'a>(item: &'a JsonMap, key: &str) -> Option<&'a str> {
    text(item, key).filter(|text| !text.is_empty())
}

/// The type of an item. A caller can leave it out for a message.
pub(crate) fn kind_of(item: &JsonMap) -> &str {
    text(item, "type").unwrap_or("message")
}

/// The text of a field that each item of this type has.
fn needed<'a>(item: &'a JsonMap, key: &str) -> Result<&'a str> {
    text(item, key).ok_or_else(|| {
        let kind: String = kind_of(item).chars().take(64).collect();
        Failure::broken(format!("The item '{kind}' has no text in '{key}'."))
    })
}

fn needed_object<'a>(item: &'a JsonMap, key: &str) -> Result<&'a JsonMap> {
    let object = item.get(key).and_then(Value::as_object);
    object.ok_or_else(|| Failure::broken(format!("An item has no object in '{key}'.")))
}

fn objects<'a>(item: &'a JsonMap, key: &str) -> Result<impl Iterator<Item = Result<&'a JsonMap>>> {
    let wrong = move || Failure::broken(format!("An item has no list of objects in '{key}'."));
    let list = match item.get(key) {
        None | Some(Value::Null) => [].as_slice(),
        Some(list) => list.as_array().ok_or_else(wrong)?,
    };
    Ok(list
        .iter()
        .map(move |part| part.as_object().ok_or_else(wrong)))
}

/// What the session knows about the questions of the agent.
#[derive(Debug, Default)]
pub(crate) struct Questions<'a> {
    /// The open questions in the order of the agent.
    pub(crate) open: Vec<Content>,
    /// The id of the agent for each id of the caller.
    pub(crate) ids: BTreeMap<String, String>,
    /// The same for questions that somebody answered already.
    pub(crate) answered: BTreeMap<String, String>,
    /// The words for an item in an error: from the caller, or from the store.
    pub(crate) is_stored: bool,
    pub(crate) session: Option<&'a Session>,
}

impl Questions<'_> {
    fn open(&self, id: &str) -> Result<(&str, &Content)> {
        let native = self.ids.get(id);
        let found = native.and_then(|native| {
            let mut open = self.open.iter();
            let is_it = |it: &&Content| it.as_approval_request().is_some_and(|it| it.id == *native);
            Some((native.as_str(), open.find(is_it)?))
        });
        found.ok_or_else(|| not_open(id))
    }
}

/// The id of a call. Only some types have a field for it, and others carry it in their JSON form.
pub(crate) fn call_id(content: &Content) -> Option<String> {
    match &content.kind {
        ContentKind::FunctionCall(call) => Some(call.call_id.clone()),
        ContentKind::FunctionResult(result) => Some(result.call_id.clone()),
        ContentKind::Text(_) | ContentKind::Usage(_) => None,
        _ => Some(content.to_json().get("call_id")?.as_str()?.to_owned()),
    }
}

/// The id of the call that a content answers, when it is a result of a tool.
pub(crate) fn answered_call(content: &Content) -> Option<String> {
    let is_result = content.type_name().ends_with("_result");
    is_result.then(|| call_id(content)).flatten()
}

/// The answer to a question that is not open in this session.
pub(crate) fn not_open(id: &str) -> Failure {
    let id: String = id.chars().take(256).collect();
    Failure::prompt(format!("No native pending approval matches '{id}'."))
}

/// The messages for the items of a caller. When there is an answer to a question, all open questions come first, because the model must
/// see the calls before their results. A call that runs at the provider comes only when `with_hosted`.
pub(crate) fn input_messages(
    items: &[JsonMap],
    questions: &Questions<'_>,
    with_hosted: bool,
) -> Result<Vec<Message>> {
    let mut messages = Vec::with_capacity(items.len() + 1);
    if items
        .iter()
        .any(|item| kind_of(item) == "mcp_approval_response")
    {
        let requests = questions.open.iter().filter(|request| {
            let call = request.as_approval_request();
            let call = call.and_then(|request| request.function_call.as_function_call());
            call.is_some_and(|call| with_hosted || !call.hosted)
        });
        let requests: Vec<Content> = requests.cloned().collect();
        if !requests.is_empty() {
            messages.push(Message::new(Role::ASSISTANT, requests));
        }
    }
    for item in items {
        messages.push(message(item, questions)?);
    }
    Ok(messages)
}

/// The messages for stored items. The questions and their answers are not in the conversation of the model.
pub(crate) fn history_messages(
    items: &[JsonMap],
    answered: &BTreeMap<String, String>,
) -> Result<Vec<Message>> {
    let questions = Questions {
        answered: answered.clone(),
        is_stored: true,
        ..Questions::default()
    };
    let items = items.iter().filter(|item| {
        let kind = kind_of(item);
        !matches!(kind, "mcp_approval_request" | "mcp_approval_response")
    });
    items.map(|item| message(item, &questions)).collect()
}

/// The message for one item.
fn message(item: &JsonMap, questions: &Questions<'_>) -> Result<Message> {
    let assistant = |contents| Ok(Message::new(Role::ASSISTANT, contents));
    match kind_of(item) {
        "message" | "output_message" => parts::message(item),
        "reasoning" => assistant(parts::reasoning(item)?),
        "mcp_approval_request" => {
            let (_, request) = questions.open(needed(item, "id")?)?;
            assistant(vec![request.clone()])
        }
        "mcp_approval_response" => {
            let id = needed(item, "approval_request_id")?;
            let (native, request) = questions.open(id)?;
            let call = request.as_approval_request();
            let call = call.map(|request| request.function_call.detached());
            let approved = item.get("approve") == Some(&Value::Bool(true));
            let answer = Content::approval_response(native, approved, call);
            Ok(Message::new(Role::USER, vec![answer]))
        }
        "mcp_call" => assistant(tools::mcp_call(item, &questions.answered)?),
        "oauth_consent_request" if questions.is_stored => assistant(vec![approval::consent(item)?]),
        "structured_outputs" if questions.is_stored => {
            let text = crate::output::text::text_of(item.get("output"));
            assistant(vec![Content::text(text)])
        }
        kind => tools::message(kind, item)?.ok_or_else(|| {
            let kind: String = kind.chars().take(64).collect();
            let from = if questions.is_stored {
                "OutputItem"
            } else {
                "Item"
            };
            Failure::broken(format!("Unsupported {from} type: {kind}"))
        }),
    }
}

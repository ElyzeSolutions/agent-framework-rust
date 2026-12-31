//! Checks the actions of a definition before a graph is made of them.

use std::collections::HashSet;

use agent_framework_core::types::Result;

use super::definition::{branches, failure};
use super::entry::ENTRY;
use crate::action::known_kind;
use crate::value::{Record, Value};

/// How deep actions can be in other actions.
const MAX_DEPTH: usize = 32;

/// How many actions a workflow can have.
const MAX_ACTIONS: usize = 10_000;

/// The longest text of an action in an error.
const SHOWN: usize = 200;

/// What an action must have: for each entry one of the names. The first name is the one in the error.
fn required(kind: &str, action: &Record) -> &'static [&'static [&'static str]] {
    match kind {
        "SetValue" => &[&["path", "variable"]],
        "SetVariable" | "RequestHumanInput" | "WaitForHumanInput" => &[&["variable"]],
        "SendActivity" => &[&["activity"]],
        "InvokeAzureAgent" => &[&["agent", "agentName"]],
        "GotoAction" => &[&["actionId", "target"]],
        // With `items`, the loop also names its variable in `value`.
        "Foreach" if action.get("value").is_some() => &[&["source", "items"], &["actions"]],
        "Foreach" => &[&["source"], &["actions"]],
        "If" => &[&["condition"]],
        "ConditionGroup" => &[&["conditions"]],
        "Question" => &[
            &["question", "text", "prompt"],
            &["variable", "property", "output"],
        ],
        "RequestExternalInput" => &[&["prompt", "message"], &["variable", "property", "output"]],
        "InvokeFunctionTool" => &[&["functionName"]],
        "HttpRequestAction" => &[&["url"]],
        "InvokeMcpTool" => &[&["serverUrl"], &["toolName"]],
        _ => &[],
    }
}

/// The kind of an action in the form of the documentation. An unknown kind stays as it is.
pub(super) fn kind_of(action: &Record) -> &str {
    let kind = action.get("kind").and_then(Value::as_text);
    let kind = kind.unwrap_or_default();
    known_kind(kind).unwrap_or(kind)
}

/// The id that a definition gives to an action.
pub(super) fn id_of(action: &Record) -> Option<&str> {
    let id = action.get("id").and_then(Value::as_text);
    id.filter(|id| !id.is_empty())
}

/// Where a jump goes to.
pub(super) fn target_of(action: &Record) -> Option<&str> {
    let mut names = ["target", "actionId"].into_iter();
    names.find_map(|name| action.get(name)?.as_text().filter(|id| !id.is_empty()))
}

/// Checks all actions.
///
/// # Errors
///
/// The first mistake.
pub(super) fn check(actions: &[Value]) -> Result<()> {
    if actions.is_empty() {
        let text = "Cannot build workflow with no actions. At least one action is required.";
        return Err(failure(text));
    }
    check_list(actions, 1, &mut HashSet::new(), &mut 0)
}

fn check_list<'a>(
    actions: &'a [Value],
    depth: usize,
    ids: &mut HashSet<&'a str>,
    count: &mut usize,
) -> Result<()> {
    if depth > MAX_DEPTH {
        let text = format!("The actions are nested deeper than {MAX_DEPTH} levels");
        return Err(failure(text));
    }
    for (index, action) in actions.iter().enumerate() {
        let Value::Record(fields) = action else {
            return Err(failure(format!(
                "Action at index {index} must be a dictionary"
            )));
        };
        if fields.get("kind").is_none() {
            return Err(failure(format!(
                "Action at index {index} missing 'kind' field"
            )));
        }
        check_one(fields, ids)?;
        *count = count.saturating_add(1);
        if *count > MAX_ACTIONS {
            let text = format!("A workflow can have at most {MAX_ACTIONS} actions");
            return Err(failure(text));
        }
        for branch in branches(kind_of(fields), fields) {
            check_list(branch, depth.saturating_add(1), ids, count)?;
        }
    }
    Ok(())
}

fn check_one<'a>(action: &'a Record, ids: &mut HashSet<&'a str>) -> Result<()> {
    let kind = kind_of(action);
    if action
        .get("id")
        .is_some_and(|id| !id.is_blank() && id.as_text().is_none())
    {
        return Err(failure(format!(
            "The 'id' of an action '{kind}' must be a text"
        )));
    }
    if let Some(id) = id_of(action) {
        if id == ENTRY {
            let text =
                format!("Action ID '{id}' is reserved for internal use. Choose a different ID.");
            return Err(failure(text));
        }
        if !ids.insert(id) {
            let text = format!("Duplicate action ID '{id}'. Action IDs must be unique.");
            return Err(failure(text));
        }
    }
    for names in required(kind, action) {
        if !names.iter().any(|name| action.get(name).is_some()) {
            let field = names.first().copied().unwrap_or_default();
            let action = shown(action);
            return Err(failure(format!(
                "Action '{kind}' is missing required field '{field}'. Action: {action}"
            )));
        }
    }
    check_shape(kind, action)
}

/// Checks the fields that hold other actions.
fn check_shape(kind: &str, action: &Record) -> Result<()> {
    let lists: &[&str] = match kind {
        "GotoAction" => {
            let id = id_of(action);
            if id.is_some() && id == target_of(action) {
                let id = id.unwrap_or_default();
                return Err(failure(format!(
                    "Action '{id}' has a direct self-referencing GotoAction, which would cause an infinite loop."
                )));
            }
            return Ok(());
        }
        "ConditionGroup" => {
            for name in ["else", "default"] {
                if action.get(name).is_some() {
                    return Err(failure(format!(
                        "Action 'ConditionGroup' field '{name}' is not supported; use 'elseActions' instead."
                    )));
                }
            }
            &["conditions", "elseActions"]
        }
        "If" => &["then", "actions", "else"],
        "Foreach" => &["actions"],
        _ => return Ok(()),
    };
    for name in lists {
        must_be_list(kind, name, action.get(name))?;
    }
    if kind == "ConditionGroup" {
        for branch in action
            .get("conditions")
            .and_then(Value::as_table)
            .unwrap_or_default()
        {
            must_be_list(kind, "conditions.actions", branch.get("actions"))?;
        }
    }
    Ok(())
}

fn must_be_list(kind: &str, name: &str, value: Option<&Value>) -> Result<()> {
    match value {
        None | Some(Value::Blank | Value::Table(_)) => Ok(()),
        Some(_) => Err(failure(format!(
            "Action '{kind}' field '{name}' must be a list"
        ))),
    }
}

/// The names of the fields and the id. The values can be private, so an error does not show them.
fn shown(action: &Record) -> String {
    let id = id_of(action).unwrap_or("without an id");
    let names: Vec<_> = action.iter().map(|(name, _)| name).collect();
    let text = format!("{id} ({})", names.join(", "));
    text.chars().take(SHOWN).collect()
}

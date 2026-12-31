//! What a person said to one approval: yes or no, and changed arguments.

use agent_framework_core::types::JsonMap;
use serde_json::Value;

use crate::json::read_object;
use crate::resume::ResumeProblem;

/// The codes for answers to approvals.
pub(crate) const INVALID: &str = "APPROVAL_RESUME_INVALID";
const INVALID_RESPONSE: &str = "APPROVAL_RESUME_INVALID_RESPONSE";

/// One decision that fits to its question.
#[derive(Debug)]
pub(crate) struct Said {
    pub(crate) is_yes: bool,
    /// All arguments of the call, with the changes of the person.
    pub(crate) arguments: JsonMap,
}

impl Said {
    /// The arguments as sorted JSON without spaces.
    pub(crate) fn canonical(&self) -> String {
        canonical(&self.arguments)
    }
}

/// Sorted JSON without spaces. Two calls with the same arguments give the same text.
pub(crate) fn canonical(arguments: &JsonMap) -> String {
    let mut text = String::new();
    write_object(&mut text, arguments);
    text
}

fn write_object(text: &mut String, fields: &JsonMap) {
    let mut fields: Vec<_> = fields.iter().collect();
    fields.sort_by_key(|(name, _)| *name);
    text.push('{');
    for (position, (name, value)) in fields.into_iter().enumerate() {
        if position > 0 {
            text.push(',');
        }
        text.push_str(&Value::from(name.as_str()).to_string());
        text.push(':');
        write_value(text, value);
    }
    text.push('}');
}

fn write_value(text: &mut String, value: &Value) {
    match value {
        Value::Object(fields) => write_object(text, fields),
        Value::Array(items) => {
            text.push('[');
            for (position, item) in items.iter().enumerate() {
                if position > 0 {
                    text.push(',');
                }
                write_value(text, item);
            }
            text.push(']');
        }
        other => text.push_str(&other.to_string()),
    }
}

/// Who can change the arguments of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Editing {
    /// The person.
    Person,
    /// Nobody: the model service checks its own call.
    Hosted,
    /// Nobody: an agent inside a workflow has the call in its record, and takes only a yes or a no. A change would get lost, and the call
    /// would run with the first arguments.
    Recorded,
}

/// What the server knows about the call in a question.
pub(crate) struct Asked<'a> {
    pub(crate) id: &'a str,
    /// The arguments of the model.
    pub(crate) arguments: &'a str,
    /// The names of the arguments that the program sets. The person saw a text in place of their values.
    pub(crate) forced: &'a [String],
    pub(crate) editing: Editing,
}

/// Reads the answer to one question. An argument that the program sets keeps the value of the model, which nobody uses. A client that sends
/// one is refused.
pub(crate) fn read(payload: &Value, asked: &Asked<'_>) -> Result<Said, ResumeProblem> {
    let Asked { id, editing, .. } = *asked;
    let refuse = |text: String, code| {
        Err(ResumeProblem {
            message: text,
            code,
        })
    };
    let about = format!("Approval resume for interruptId '{id}'");
    let Some(mut payload) = read_object(payload) else {
        return refuse(format!("{about} must include an object payload."), INVALID);
    };
    let (approved, accepted) = (payload.remove("approved"), payload.remove("accepted"));
    let Some(Value::Bool(is_yes)) = approved.or(accepted) else {
        return refuse(
            format!("{about} must include a boolean accepted value."),
            INVALID,
        );
    };
    let mut arguments: JsonMap = serde_json::from_str(asked.arguments).unwrap_or_default();
    let mut forced = JsonMap::new();
    for name in asked.forced {
        if let Some((name, value)) = arguments.remove_entry(name) {
            forced.insert(name, value);
        }
    }
    let whole = payload.remove("editedArgs").filter(|it| !it.is_null());
    let changed = match whole {
        None => payload,
        Some(Value::Object(changed)) if payload.is_empty() => {
            if changed.len() != arguments.len() || !has_all(&arguments, &changed) {
                return refuse(
                    format!(
                        "{about} must provide editedArgs as a full replacement of the pending tool arguments."
                    ),
                    INVALID_RESPONSE,
                );
            }
            changed
        }
        Some(_) => {
            return refuse(
                format!(
                    "{about} must provide editedArgs as the only edited-argument representation."
                ),
                INVALID_RESPONSE,
            );
        }
    };
    if !changed.is_empty() && editing == Editing::Hosted {
        return refuse(
            format!(
                "Hosted approval resume for interruptId '{id}' does not support edited arguments."
            ),
            INVALID_RESPONSE,
        );
    }
    if !has_all(&arguments, &changed) {
        return refuse(
            format!("{about} includes unsupported edited arguments."),
            INVALID,
        );
    }
    for (name, value) in changed {
        if !arguments
            .get(&name)
            .is_some_and(|old| is_same_kind(old, &value))
        {
            return refuse(
                format!("{about} has invalid type for edited argument '{name}'."),
                INVALID_RESPONSE,
            );
        }
        if editing == Editing::Recorded && arguments.get(&name) != Some(&value) {
            return refuse(
                format!(
                    "{about} cannot change arguments: an agent in a workflow runs only the call that it asked about."
                ),
                INVALID_RESPONSE,
            );
        }
        arguments.insert(name, value);
    }
    arguments.extend(forced);
    Ok(Said { is_yes, arguments })
}

fn has_all(known: &JsonMap, names: &JsonMap) -> bool {
    names.keys().all(|name| known.contains_key(name))
}

/// Can the new value stand in the place of the old one? A whole number is good for a decimal one, but not the other way.
fn is_same_kind(old: &Value, new: &Value) -> bool {
    match old {
        Value::Null => true,
        Value::Bool(_) => new.is_boolean(),
        Value::Number(number) if number.is_f64() => new.is_number(),
        Value::Number(_) => new.is_i64() || new.is_u64(),
        Value::String(_) => new.is_string(),
        Value::Array(_) => new.is_array(),
        Value::Object(_) => new.is_object(),
    }
}

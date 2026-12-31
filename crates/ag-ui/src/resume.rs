//! The answers of a person to the questions of the last run.

use std::collections::BTreeSet;

use agent_framework_core::types::JsonMap;
use serde::Serialize;
use serde_json::Value;

use crate::json::{first_text, is_filled};
use crate::protocol::{RunInput, entry_payload};

/// One answer, read with patience: an entry that is none is left out.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ResumeAnswer {
    /// The id of the question.
    pub id: String,
    /// What the person said.
    pub value: Value,
    /// `resolved`, `cancelled`, or nothing in an old form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// One answer to a question that the server knows, read strictly.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct StrictAnswer {
    /// The id of the question.
    pub interrupt_id: String,
    /// `resolved` or `cancelled`.
    pub status: String,
    /// What the person said.
    pub payload: Value,
}

/// The place of the answers in a request: `resume`, or an old place in the forwarded properties.
#[must_use]
pub fn find_resume(resume: Option<&Value>, forwarded_props: Option<&Value>) -> Option<Value> {
    let is_there = |value: &&Value| !value.is_null();
    let props = forwarded_props.and_then(Value::as_object);
    let in_command = || props?.get("command")?.get("resume");
    let found = resume
        .filter(is_there)
        .or_else(|| in_command().filter(is_there))
        .or_else(|| props?.get("resume").filter(is_there));
    found.cloned()
}

impl RunInput {
    /// The answers in this request, in whatever place the client put them.
    #[must_use]
    pub fn answers(&self) -> Option<Value> {
        let resume = self.resume.as_ref();
        let resume = resume.and_then(|entries| serde_json::to_value(entries).ok());
        let props = self.forwarded_props.clone().map(Value::Object);
        find_resume(resume.as_ref(), props.as_ref())
    }

    /// Does the client only want to see the stored conversation again?
    ///
    /// With `with_checkpoints` a request that names a checkpoint is work, not a replay.
    #[must_use]
    pub fn is_replay(&self, with_checkpoints: bool) -> bool {
        if !self.messages.is_empty() || self.answers().is_some() {
            return false;
        }
        let names = ["checkpoint_id", "checkpointId"];
        let props = self.forwarded_props.as_ref();
        let names_one = props.is_some_and(|props| {
            names
                .iter()
                .any(|name| props.get(*name).is_some_and(is_filled))
        });
        !(with_checkpoints && names_one)
    }
}

/// The entries in the answers: a list, an object around a list, or one entry alone.
fn entries(answers: &Value) -> Option<Vec<&Value>> {
    match answers {
        Value::Array(entries) => Some(entries.iter().collect()),
        Value::Object(fields) => {
            let inner = ["interrupts", "interrupt"]
                .iter()
                .find_map(|name| fields.get(*name)?.as_array());
            Some(inner.map_or_else(|| vec![answers], |entries| entries.iter().collect()))
        }
        _ => None,
    }
}

/// All answers that can be read.
#[must_use]
pub fn read_answers(answers: &Value) -> Vec<ResumeAnswer> {
    let read = |fields: &JsonMap| {
        let id = first_text(fields, &["id", "interruptId", "interrupt_id", "toolCallId"])?;
        let status = fields.get("status").and_then(Value::as_str);
        Some(ResumeAnswer {
            id,
            value: entry_payload(fields.clone()),
            status: status.filter(|it| !it.is_empty()).map(str::to_owned),
        })
    };
    let entries = entries(answers).unwrap_or_default();
    entries
        .into_iter()
        .filter_map(|entry| read(entry.as_object()?))
        .collect()
}

/// All answers. One that is wrong makes all of them wrong.
///
/// # Errors
///
/// A text that says what is wrong.
pub fn read_answers_strictly(answers: &Value) -> Result<Vec<StrictAnswer>, String> {
    let Some(entries) = entries(answers) else {
        return Err(
            "Resume payload must be a list of entries or an object containing interrupt entries."
                .into(),
        );
    };
    if entries.is_empty() {
        return Err("Resume payload must include at least one interrupt entry.".into());
    }
    entries
        .into_iter()
        .map(|entry| {
            let Value::Object(fields) = entry else {
                return Err("Each resume entry must be an object.".to_owned());
            };
            let names = ["interruptId", "interrupt_id", "id", "toolCallId"];
            let Some(interrupt_id) = first_text(fields, &names) else {
                return Err("Each resume entry must include interruptId.".to_owned());
            };
            let status = first_text(fields, &["status"]).unwrap_or_else(|| "resolved".to_owned());
            if status != "resolved" && status != "cancelled" {
                return Err(format!("Unsupported resume status '{status}'."));
            }
            Ok(StrictAnswer {
                interrupt_id,
                status,
                payload: entry_payload(fields.clone()),
            })
        })
        .collect()
}

/// The codes of one kind of run for answers that do not fit to the questions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ResumeCodes {
    pub(crate) required: &'static str,
    pub(crate) invalid: &'static str,
    pub(crate) unknown: &'static str,
    pub(crate) missing: &'static str,
}

/// Why the answers do not fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResumeProblem {
    pub(crate) message: String,
    pub(crate) code: &'static str,
}

/// Reads the answers, and checks that each open question has one answer and no other question has one.
pub(crate) fn check_answers(
    answers: Option<&Value>,
    open: &BTreeSet<String>,
    codes: ResumeCodes,
) -> Result<Vec<StrictAnswer>, ResumeProblem> {
    let problem = |message: String, code| ResumeProblem { message, code };
    let Some(answers) = answers.or_else(|| open.is_empty().then_some(&Value::Null)) else {
        let text = "Pending interrupts require a resume entry for every interruptId.";
        return Err(problem(text.to_owned(), codes.required));
    };
    let read = read_answers_strictly(answers).map_err(|text| problem(text, codes.invalid))?;
    if open.is_empty() {
        return Ok(read);
    }
    let mut seen = BTreeSet::new();
    for answer in &read {
        let id = &answer.interrupt_id;
        if !seen.insert(id) {
            let text = format!("Resume includes duplicate interruptId '{id}'.");
            return Err(problem(text, codes.invalid));
        }
    }
    if let Some(id) = seen.iter().find(|id| !open.contains(**id)) {
        let text = format!("No pending interrupt found for resume interruptId '{id}'.");
        return Err(problem(text, codes.unknown));
    }
    if let Some(id) = open.iter().find(|id| !seen.contains(id)) {
        let text = format!("Resume omitted pending interruptId '{id}'.");
        return Err(problem(text, codes.missing));
    }
    Ok(read)
}

//! What a manager thinks about the progress.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_workflows::{DataType, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::json::read_object;
use crate::invalid;

/// One answer in a [`MagenticProgressLedger`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MagenticProgressLedgerItem<T> {
    /// Why the manager says it.
    #[serde(default)]
    pub reason: String,
    /// The answer.
    pub answer: T,
}

/// What a manager thinks about the progress of a task, and who speaks next.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MagenticProgressLedger {
    /// The task is done, and the final answer comes.
    pub is_request_satisfied: MagenticProgressLedgerItem<bool>,
    /// The team does the same again and again.
    pub is_in_loop: MagenticProgressLedgerItem<bool>,
    /// The last messages helped.
    pub is_progress_being_made: MagenticProgressLedgerItem<bool>,
    /// The name of the next participant.
    pub next_speaker: MagenticProgressLedgerItem<String>,
    /// What the next participant must do.
    pub instruction_or_question: MagenticProgressLedgerItem<String>,
}

impl WorkflowData for MagenticProgressLedger {
    fn data_type() -> DataType {
        DataType::named("magentic_progress_ledger")
    }
}

impl<T> From<T> for MagenticProgressLedgerItem<T> {
    fn from(answer: T) -> Self {
        Self {
            reason: String::new(),
            answer,
        }
    }
}

impl MagenticProgressLedger {
    /// All goes well, and this participant speaks next.
    pub fn speak(name: impl Into<String>, instruction: impl Into<String>) -> Self {
        Self {
            is_progress_being_made: true.into(),
            next_speaker: name.into().into(),
            instruction_or_question: instruction.into().into(),
            ..Self::default()
        }
    }

    /// The task is done.
    #[must_use]
    pub fn satisfied() -> Self {
        Self {
            is_request_satisfied: true.into(),
            is_progress_being_made: true.into(),
            ..Self::default()
        }
    }

    /// The same, but the team makes no progress.
    #[must_use]
    pub fn without_progress(self) -> Self {
        Self {
            is_progress_being_made: false.into(),
            ..self
        }
    }

    /// Reads the answer of a model.
    ///
    /// The JSON can be in a code block or between other text, and a missing reason is no mistake.
    ///
    /// # Errors
    ///
    /// The text has no JSON object, or an answer is missing. Without a task that is done, the next participant and its instruction must
    /// be there.
    pub fn read(text: &str) -> Result<Self> {
        let answers = read_object(text)?;
        let is_request_satisfied = item(&answers, "is_request_satisfied", yes_or_no)?;
        let is_done = is_request_satisfied.answer;
        let word = |key| match item(&answers, key, words) {
            Err(_) if is_done => Ok(MagenticProgressLedgerItem::default()),
            other => other,
        };
        Ok(Self {
            is_in_loop: item(&answers, "is_in_loop", yes_or_no)?,
            is_progress_being_made: item(&answers, "is_progress_being_made", yes_or_no)?,
            next_speaker: word("next_speaker")?,
            instruction_or_question: word("instruction_or_question")?,
            is_request_satisfied,
        })
    }
}

fn item<T>(
    answers: &JsonMap,
    key: &str,
    read: fn(&Value) -> Option<T>,
) -> Result<MagenticProgressLedgerItem<T>> {
    let entry = answers.get(key);
    let answer = entry.and_then(|entry| read(entry.get("answer")?));
    let answer = answer.ok_or_else(|| {
        invalid(format!(
            "The progress ledger has no good answer for '{key}'."
        ))
    })?;
    let reason = entry.and_then(|entry| entry.get("reason")?.as_str());
    let reason = reason.unwrap_or_default().to_owned();
    Ok(MagenticProgressLedgerItem { reason, answer })
}

/// Some models write `"true"` in place of `true`.
fn yes_or_no(answer: &Value) -> Option<bool> {
    let text = answer.as_str().map(str::to_ascii_lowercase);
    match text.as_deref() {
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => answer.as_bool(),
    }
}

fn words(answer: &Value) -> Option<String> {
    answer.as_str().map(str::to_owned)
}

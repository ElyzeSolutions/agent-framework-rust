//! The version of a step.
//!
//! The host finds the function of a step by its name only, and does not tell the function the version. So the version travels in the
//! input. The app writes it when an orchestration wants the step, and takes it out before the code of the step sees the input.

use agent_framework_durable::durabletask::wire::OrchestratorResponse;
use agent_framework_durable::durabletask::wire::orchestrator_action::OrchestratorActionType;
use serde::{Deserialize, Serialize};

/// The input of a step together with its version.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Versioned {
    #[serde(rename = "$version")]
    pub(crate) version: String,
    /// The text as the code wrote it. The scheduler library compares it with the one that the code writes later.
    pub(crate) input: Option<String>,
}

/// Writes the version of each step into its input. A step without a version keeps its input as it is.
pub(crate) fn mark(answer: &mut OrchestratorResponse) {
    for action in &mut answer.actions {
        let Some(OrchestratorActionType::ScheduleTask(step)) = &mut action.orchestrator_action_type
        else {
            continue;
        };
        let version = step.version.clone().unwrap_or_default();
        let input = step.input.clone();
        // An input can have text of a caller. If it looks like a mark, it gets a real one, so that a caller cannot choose the version.
        if version.is_empty() && !input.as_deref().is_some_and(is_marked) {
            continue;
        }
        step.input = serde_json::to_string(&Versioned { version, input }).ok();
    }
}

/// Takes the version out of the input of a step.
pub(crate) fn unmark(input: String) -> Versioned {
    read(&input).unwrap_or(Versioned {
        version: String::new(),
        input: Some(input),
    })
}

/// The input is a mark, or a text with one: a host can give the text to a step without its quotes.
fn is_marked(input: &str) -> bool {
    let mut text = input.to_owned();
    loop {
        if read(&text).is_some() {
            return true;
        }
        match serde_json::from_str(&text) {
            Ok(inner) => text = inner,
            Err(_) => return false,
        }
    }
}

fn read(input: &str) -> Option<Versioned> {
    serde_json::from_str(input).ok()
}

#[cfg(test)]
mod tests;

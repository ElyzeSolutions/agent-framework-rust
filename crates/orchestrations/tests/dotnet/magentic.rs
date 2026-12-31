//! What the tests of Magentic share.

use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::types::Message;
use agent_framework_orchestrations::{
    MAGENTIC_ORCHESTRATOR_EVENT, MagenticBuilder, MagenticOrchestratorEvent,
};
use agent_framework_testkit::ScriptedAgent;
use agent_framework_workflows::WorkflowEvent;
use serde_json::json;

use crate::common::echo;

/// A manager that gives these answers, one after the other.
pub fn replay(answers: impl IntoIterator<Item = impl Into<String>>) -> Arc<ScriptedAgent> {
    let answers: Vec<String> = answers.into_iter().map(Into::into).collect();
    ScriptedAgent::new("Manager", move |run, _| {
        let answer = answers.get(run - 1).cloned();
        answer.unwrap_or_else(|| panic!("the manager has no answer for its run {run}"))
    })
}

/// The answer about the progress, in the form that a model writes.
pub fn ledger(satisfied: bool, in_loop: bool, progress: bool, speaker: &str, say: &str) -> String {
    let answer = |answer: serde_json::Value| json!({"answer": answer, "reason": "test reason"});
    let ledger = json!({
        "is_request_satisfied": answer(json!(satisfied)),
        "is_in_loop": answer(json!(in_loop)),
        "is_progress_being_made": answer(json!(progress)),
        "next_speaker": answer(json!(speaker)),
        "instruction_or_question": answer(json!(say)),
    });
    format!("{ledger:#}")
}

/// All goes well, and the worker is next.
pub fn work(say: &str) -> String {
    ledger(false, false, true, "Worker", say)
}

/// The task is done.
pub fn satisfied() -> String {
    ledger(true, false, true, "Worker", "Done")
}

/// The participant "Worker" and this manager.
pub fn team(manager: &Arc<ScriptedAgent>) -> MagenticBuilder {
    let manager: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(manager);
    MagenticBuilder::new([echo("Worker")]).manager_agent(manager)
}

/// The events of the orchestrator: `plan`, `replan` or `progress`.
pub fn shown(events: &[WorkflowEvent]) -> Vec<&'static str> {
    let own = events.iter().filter_map(|event| match event {
        WorkflowEvent::Custom { name, data, .. } if name == MAGENTIC_ORCHESTRATOR_EVENT => {
            Some(match data.get().unwrap() {
                MagenticOrchestratorEvent::PlanCreated(_) => "plan",
                MagenticOrchestratorEvent::Replanned(_) => "replan",
                MagenticOrchestratorEvent::ProgressLedgerUpdated(_) => "progress",
                other => panic!("{other:?} is new"),
            })
        }
        _ => None,
    });
    own.collect()
}

pub fn warnings(events: &[WorkflowEvent]) -> Vec<&str> {
    let warnings = events.iter().filter_map(|event| match event {
        WorkflowEvent::Warning { message, .. } => Some(message.as_str()),
        _ => None,
    });
    warnings.collect()
}

pub fn has(messages: &[Message], author: &str, text: &str) -> bool {
    let is_it = |one: &Message| one.author_name.as_deref() == Some(author) && one.text() == text;
    messages.iter().any(is_it)
}

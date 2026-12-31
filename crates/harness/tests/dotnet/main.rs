//! Tests of Microsoft Agent Framework for .NET that have no test with the same meaning in Python. Each one keeps its name.
#![cfg(test)]

mod agent_file_store_contract_tests;
mod agent_mode_provider_tests;
mod ai_judge_loop_evaluator_tests;
#[path = "../core/background.rs"]
mod background;
mod background_agents_provider_tests;
mod background_task_completion_loop_evaluator_tests;
mod completion_marker_loop_evaluator_tests;
mod feature_usage_activation_tests;
mod file_access_provider_tests;
mod file_editor_tests;
mod file_memory_provider_tests;
mod file_system_agent_file_store_tests;
#[path = "../core/harness.rs"]
mod harness;
mod harness_agent_tests;
mod in_memory_agent_file_store_tests;
mod loop_agent_tests;
mod loop_evaluation_tests;
mod multi_step_operation_timeout_tests;
mod store_paths_tests;
#[path = "../core/stores.rs"]
#[expect(dead_code, reason = "this test program uses a part of it")]
mod stores;
#[path = "../core/support.rs"]
#[expect(dead_code, reason = "this test program uses a part of it")]
mod support;
#[path = "../core/talk.rs"]
mod talk;
mod todo_completion_loop_evaluator_tests;
mod todo_provider_tests;
mod tool_approval_agent_tests;
mod tool_approval_rule_tests;

use agent_framework_core::types::{Message, Role};
use agent_framework_core::{AgentInfo, Session};
use agent_framework_harness::looping::{Decision, LoopCondition, LoopRound};
use agent_framework_testkit::answer;

/// Asks a condition after a round with this request and this answer.
async fn decide(condition: &impl LoopCondition, request: Message, text: &str) -> Decision {
    let mut round = LoopRound::new(AgentInfo::default(), Some(Session::new()));
    round.original_input = vec![request];
    let said = agent_framework_core::types::Content::text(text);
    round.answer.messages = answer(vec![said]).messages;
    condition.decide(&round).await.unwrap()
}

/// The text of the next input.
fn next_text(decision: &Decision) -> Option<String> {
    let input = decision.input()?;
    assert!(input.iter().all(|message| message.role == Role::USER));
    Some(input.iter().map(Message::text).collect())
}

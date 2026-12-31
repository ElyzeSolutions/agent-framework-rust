//! Tests of .NET for behavior that no Python test covers. Each one keeps its name.
#![cfg(test)]

#[path = "../common/mod.rs"]
mod common;
mod concurrent_workflow_builder_tests;
mod group_chat_orchestration_tests;
mod group_chat_workflow_builder_tests;
mod handoff;
mod handoff_agent_executor_tests;
mod handoff_message_filter_tests;
mod handoff_orchestration_tests;
mod handoff_workflow_builder_tests;
mod helpers;
mod magentic;
mod magentic_manager_tests;
mod magentic_orchestration_tests;
mod magentic_progress_ledger_tests;
mod prompt_templates_tests;
mod round_robin_group_chat_manager_tests;
mod sample_smoke_test;
mod sequential_workflow_builder_tests;
mod workflow_feature_usage_tests;
mod workflow_host_smoke_tests;

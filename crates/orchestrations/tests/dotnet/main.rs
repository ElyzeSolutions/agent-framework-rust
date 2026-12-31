//! Tests of .NET for behavior that no Python test covers. Each one keeps its name.
#![cfg(test)]

#[path = "../common/mod.rs"]
mod common;
mod concurrent_workflow_builder_tests;
mod group_chat_orchestration_tests;
mod group_chat_workflow_builder_tests;
mod helpers;
mod round_robin_group_chat_manager_tests;
mod sequential_workflow_builder_tests;

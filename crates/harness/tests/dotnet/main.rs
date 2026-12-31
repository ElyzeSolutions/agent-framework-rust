//! Tests of Microsoft Agent Framework for .NET that have no test with the same meaning in Python. Each one keeps its name.
#![cfg(test)]

mod feature_usage_activation_tests;
#[path = "../core/talk.rs"]
mod talk;
mod tool_approval_agent_tests;
mod tool_approval_rule_tests;

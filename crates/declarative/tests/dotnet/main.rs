//! Tests of Microsoft Agent Framework for .NET whose rule no Python test has. Each one keeps its name.
#![cfg(test)]

mod agent_bot_element_yaml_tests;
mod aggregator_prompt_agent_factory_tests;
mod chat_client_agent_factory_tests;
mod feature_usage_activation_tests;
mod kit;
mod record_conversion_tests;
#[expect(dead_code, reason = "the other targets use these parts")]
#[path = "../support/mod.rs"]
mod support;
mod tool_conversion_tests;

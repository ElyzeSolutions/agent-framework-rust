//! Tests of Microsoft Agent Framework for .NET whose rule no Python test has. Each one keeps its name.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    clippy::assert_is_empty,
    reason = "a test reads better with a JSON value in place, and with `is_empty`"
)]

#[path = "../support/mod.rs"]
#[expect(dead_code, reason = "the other targets use these parts")]
mod support;

mod kit;

mod agent_mcp_skill_tests;
mod agent_mcp_skills_discovery_selection_tests;
mod agent_mcp_skills_serialization_tests;
mod agent_mcp_skills_tests;
mod feature_usage_activation_tests;
mod json_element_comparer_tests;
mod list_agent_tools_with_tasks_tests;
mod mcp_cache_tests;
mod mcp_skill_frontmatter_parser_tests;
mod mcp_task_options_tests;
mod origin_pinning_handler_tests;
mod task_aware_mcp_client_ai_function_tests;

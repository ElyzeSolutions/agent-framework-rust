//! Tests of Microsoft Agent Framework for .NET that have no test with the same meaning in Python. Each one keeps its name.
#![cfg(test)]

mod agent_file_skill_script_tests;
mod agent_file_skills_source_script_tests;
mod agent_inline_skill_content_builder_tests;
mod agent_inline_skill_resource_tests;
mod agent_inline_skill_script_tests;
mod agent_inline_skill_tests;
mod agent_skill_frontmatter_parser_tests;
mod agent_skill_frontmatter_validator_tests;
mod agent_skills_provider_builder_tests;
mod agent_skills_provider_tests;
mod caching_agent_skills_source_tests;
mod disk;
mod file_agent_skill_loader_tests;
mod filtering_agent_skills_source_tests;
#[path = "../core/logs.rs"]
mod logs;
mod skill_script_argument_marshaler_tests;
mod support;

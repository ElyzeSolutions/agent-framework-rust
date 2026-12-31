//! Tests of Microsoft Agent Framework for .NET whose rule no Python test has. Each one keeps its name.
#![cfg(test)]

mod agent_bot_element_yaml_tests;
mod aggregator_prompt_agent_factory_tests;
mod chat_client_agent_factory_tests;
mod chat_message_extensions_tests;
mod condition_group_executor_test;
mod conversations;
mod declarative_workflow_options_test;
mod declarative_workflow_test;
mod default_http_request_handler_tests;
mod entity_extractor_test;
mod feature_usage_activation_tests;
mod foreach_executor_test;
mod http_request_executor_test;
mod invoke_agent_failure_test;
mod invoke_azure_agent_executor_test;
mod invoke_function_tool_executor_test;
mod invoke_mcp_tool_executor_test;
mod kit;
mod parse_value_executor_test;
mod question_executor_test;
mod question_workflow_test;
mod record_conversion_tests;
mod root_executor_tests;
#[expect(dead_code, reason = "the other targets use these parts")]
#[path = "../support/mod.rs"]
mod support;
mod tables;
mod template_extensions_tests;
mod tool_conversion_tests;
mod variables;
mod workflow_expression_engine_tests;

//! Tests of Microsoft Agent Framework for .NET whose rule no Python test has. Each one keeps its name.
#![cfg(test)]

mod add_conversation_message_executor_test;
mod agent_bot_element_yaml_tests;
mod aggregator_prompt_agent_factory_tests;
mod chat_client_agent_factory_tests;
mod chat_message_extensions_tests;
mod clear_all_variables_executor_test;
mod condition_group_executor_test;
mod conversations;
mod copy_conversation_messages_executor_test;
mod create_conversation_executor_test;
mod declarative_workflow_context_tests;
mod declarative_workflow_options_extensions_tests;
mod declarative_workflow_options_test;
mod declarative_workflow_test;
mod default_http_request_handler_tests;
mod default_mcp_tool_handler_lifetime_tests;
mod default_mcp_tool_handler_tests;
mod edit_table_executor_test;
mod edit_table_v2_executor_test;
mod entity_extractor_test;
mod feature_usage_activation_tests;
mod foreach_executor_test;
mod http_request_executor_test;
mod invoke_agent_failure_test;
mod invoke_azure_agent_executor_test;
mod invoke_function_tool_executor_test;
mod invoke_mcp_tool_executor_test;
mod json_document_extensions_tests;
mod kit;
mod parse_value_executor_test;
mod question_executor_test;
mod question_workflow_test;
mod recalc_engine_factory_tests;
mod record_conversion_tests;
mod reset_variable_executor_test;
mod retrieve_conversation_message_executor_test;
mod retrieve_conversation_messages_executor_test;
mod root_executor_tests;
mod set_multiple_variables_executor_test;
mod set_text_variable_executor_test;
mod set_variable_executor_test;
#[expect(dead_code, reason = "the other targets use these parts")]
#[path = "../support/mod.rs"]
mod support;
mod tables;
mod template_extensions_tests;
mod tool_conversion_tests;
mod variables;
mod workflow_expression_engine_tests;

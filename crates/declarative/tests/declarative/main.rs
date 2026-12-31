//! The tests of the Python package `declarative`.
#![cfg(test)]

#[path = "../support/mod.rs"]
mod support;
mod test_declarative_approval_binding;
mod test_declarative_loader;
mod test_declarative_models;
mod test_declarative_state_path_safety;
mod test_default_http_request_handler;
mod test_default_mcp_tool_handler;
mod test_function_tool_executor;
mod test_graph_coverage;
mod test_graph_executors;
mod test_graph_workflow_integration;
mod test_http_request_executor;
mod test_http_request_yaml_integration;
mod test_invoke_mcp_tool_executor;
mod test_powerfx_functions;
mod test_powerfx_safe;
mod test_powerfx_yaml_compatibility;
mod test_workflow_factory;
mod test_workflow_generated_ids;
mod test_workflow_samples_integration;
mod test_workflow_state;

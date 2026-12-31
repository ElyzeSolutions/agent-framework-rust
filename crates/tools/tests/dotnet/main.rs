//! The tests of behavior that only the .NET packages cover.
#![cfg(test)]

mod approval_propagation_tests;
mod code;
mod code_cases;
mod container_user_tests;
mod docker_shell_executor_tests;
#[path = "../tools/executors.rs"]
mod executors;
mod feature_usage_activation_tests;
mod file_mount_helper_tests;
mod file_mount_tests;
mod head_tail_buffer_tests;
#[path = "../tools/host.rs"]
mod host;
mod instruction_builder_tests;
mod interpreter_resolution_tests;
mod local_code_act_lifecycle_tests;
mod local_code_act_provider_options_tests;
mod local_code_act_provider_tests;
mod local_code_act_result_reporting_tests;
mod local_execute_code_function_integration_tests;
mod local_shell_executor_tests;
mod os_cases;
mod path_validation_tests;
mod process_execution_limits_tests;
mod sample;
mod shell_environment_provider_tests;
mod shell_policy_tests;
mod shell_resolver_tests;
mod shell_session_tests;

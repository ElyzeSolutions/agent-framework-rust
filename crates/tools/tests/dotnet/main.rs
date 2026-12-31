//! The tests of behavior that only the .NET packages cover.
#![cfg(test)]

mod container_user_tests;
mod docker_shell_executor_tests;
#[path = "../tools/executors.rs"]
mod executors;
mod head_tail_buffer_tests;
#[path = "../tools/host.rs"]
mod host;
mod local_shell_executor_tests;
mod shell_environment_provider_tests;
mod shell_policy_tests;
mod shell_resolver_tests;
mod shell_session_tests;

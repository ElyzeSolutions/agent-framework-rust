//! Tests of .NET for behavior that no Python test covers. Each one keeps its name.
#![cfg(test)]

mod logging_agent_tests;
mod logging_chat_client_tests;
mod open_telemetry_agent_tests;
mod open_telemetry_chat_client_tests;
#[path = "../core/test_observability/small_agent.rs"]
mod small_agent;
mod support;

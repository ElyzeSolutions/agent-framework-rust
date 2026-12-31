//! Tests of Microsoft Agent Framework for Python. Each one keeps its name.
#![cfg(test)]

mod server;
mod store;
mod test_agents;
mod test_function_invocation_recovery;
mod test_harness_tool_approval;
mod test_mcp;
mod test_mcp_skills;
mod test_security;

use test_security::map;

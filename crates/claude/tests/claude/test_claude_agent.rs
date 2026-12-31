//! `test_claude_agent.py`

mod test_apply_runtime_options;
mod test_claude_agent_error_handling;
mod test_claude_agent_function_approval;
mod test_claude_agent_init;
mod test_claude_agent_lifecycle;
mod test_claude_agent_permissions;
mod test_claude_agent_run;
mod test_claude_agent_run_stream;
mod test_claude_agent_session_management;
mod test_claude_agent_settings;
mod test_claude_agent_structured_output;
mod test_claude_agent_telemetry;
mod test_claude_agent_tool_conversion;
mod test_format_prompt;
mod test_prepare_client_options;

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use agent_framework_testkit::tool;

/// Greets by name.
fn greet() -> Tool {
    let greet = |arguments: &JsonMap| format!("Hello, {}!", arguments["name"].as_str().unwrap());
    tool("greet", &["name"], greet)
}

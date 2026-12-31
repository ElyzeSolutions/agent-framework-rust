//! `test_observability.py`: the switches of the telemetry, the names, and the span of a tool. The parts for models and agents are in the
//! crate `telemetry`.

mod switches;
mod tool_span;

use agent_framework_core::telemetry::names::{self, operation};

#[test]
fn test_enum_values() {
    assert_eq!(names::OPERATION, "gen_ai.operation.name");
    assert_eq!(names::SYSTEM, "gen_ai.system");
    assert_eq!(names::REQUEST_MODEL, "gen_ai.request.model");
    assert_eq!(operation::CHAT, "chat");
    assert_eq!(operation::EXECUTE_TOOL, "execute_tool");
    assert_eq!(operation::INVOKE_AGENT, "invoke_agent");
}

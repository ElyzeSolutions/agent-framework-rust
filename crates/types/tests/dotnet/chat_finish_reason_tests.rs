//! `ChatCompletion/ChatFinishReasonTests.cs`

use agent_framework_types::FinishReason;
use serde_json::json;

use crate::support::is_saved;

#[test]
fn singletons_use_known_values() {
    for (reason, name) in [
        (FinishReason::STOP, "stop"),
        (FinishReason::LENGTH, "length"),
        (FinishReason::TOOL_CALLS, "tool_calls"),
        (FinishReason::CONTENT_FILTER, "content_filter"),
    ] {
        assert_eq!(reason.as_str(), name);
        is_saved(&reason, &json!(name));
    }
}

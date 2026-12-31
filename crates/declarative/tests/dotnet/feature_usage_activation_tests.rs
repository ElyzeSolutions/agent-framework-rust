use agent_framework_core::telemetry::{FreshProcess, features};

use crate::kit::{TEST_AGENT, make};

/// The number of the feature is the one of Python.
#[test]
fn chat_client_prompt_agent_factory_marks_feature_usage_async() {
    let process = FreshProcess::start();
    make(TEST_AGENT);
    let expected = format!("v1.{:x}", 1_u128 << features::DECLARATIVE_AGENT);
    assert_eq!(process.token(), Some(expected));
}

//! `FeatureUsageActivationTests.cs`

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::Message;
use agent_framework_mem0::MemoryScope;
use agent_framework_testkit::{FakeTransport, HttpReply};
use serde_json::json;

use crate::support::{before, platform};

/// The number is the one of Python: 69, not 60.
#[tokio::test]
async fn invoking_async_activates_mem0_feature_async() {
    let process = FreshProcess::start();
    let service = FakeTransport::new().otherwise(HttpReply::json(&json!([])));
    let scope = MemoryScope::user("user");
    let provider = platform(&service)
        .store_for(scope.clone())
        .search_for(scope);
    assert_eq!(process.token(), None);
    before(&provider, vec![Message::user("hello")])
        .await
        .unwrap();
    assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 69)));
}

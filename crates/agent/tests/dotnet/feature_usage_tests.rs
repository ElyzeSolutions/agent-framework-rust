//! `FeatureUsageTests.cs`

use agent_framework_agent::SessionHistory;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::{HistoryStore, Session};

/// The number is the one of Python: 12, not 13.
#[tokio::test]
async fn in_memory_chat_history_provider_activates_only_when_participating_async() {
    let process = FreshProcess::start();
    let history = SessionHistory::new();
    assert_eq!(process.token(), None);
    history.load(&Session::default()).await.unwrap();
    assert_eq!(process.token().as_deref(), Some("v1.1000"));
}

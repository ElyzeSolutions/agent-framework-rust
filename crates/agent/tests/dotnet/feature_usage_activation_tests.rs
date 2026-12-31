//! `FeatureUsageActivationTests.cs`

use agent_framework_agent::ChatAgent;
use agent_framework_core::AgentExt as _;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_testkit::{FakeClient, say};

/// The number of the agent is 0, as in Python.
#[tokio::test]
async fn chat_client_agent_non_streaming_execution_activates_core_agent_async() {
    let process = FreshProcess::start();
    let agent = ChatAgent::builder(FakeClient::new([say("Hello")]))
        .build()
        .unwrap();
    assert_eq!(process.token(), None);
    agent.run("Hello").await.unwrap();
    assert_eq!(process.token().as_deref(), Some("v1.1"));
}

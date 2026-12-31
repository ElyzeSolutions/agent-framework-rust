use agent_framework_core::AgentExt;
use agent_framework_testkit::in_time;

use crate::common::FakeCopilot;

#[tokio::test]
async fn test_start_raises_on_client_error() {
    let fake = FakeCopilot::usual().failing("launch", "Connection failed");
    let error = in_time(fake.agent().start()).await.unwrap_err();
    let text = "Failed to start GitHub Copilot client: Connection failed";
    assert!(error.message().starts_with(text), "{error}");
}

#[tokio::test]
async fn test_run_raises_on_send_error() {
    let fake = FakeCopilot::usual().failing("session.send", "Request timeout");
    let error = in_time(fake.agent().run("Hello")).await.unwrap_err();
    assert!(error.message().starts_with("GitHub Copilot request failed"));
    assert!(error.message().contains("Request timeout"));
}

#[tokio::test]
async fn test_get_or_create_session_raises_on_create_error() {
    let fake = FakeCopilot::usual().failing("session.create", "Session creation failed");
    let error = in_time(fake.agent().run("Hello")).await.unwrap_err();
    let text = "Failed to create GitHub Copilot session";
    assert!(error.message().starts_with(text));
    assert!(error.message().contains("Session creation failed"));
}

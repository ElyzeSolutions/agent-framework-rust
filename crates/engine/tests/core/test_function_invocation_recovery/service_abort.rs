//! The service keeps the conversation, and the batch stops. The service has the calls, so it needs a result for each one.

use agent_framework_testkit::{FakeClient, Fault, Logs};

use super::{assert_failed, calls, on, on_service, refuses, storing};

#[tokio::test]
async fn test_settlement_failure_does_not_mask_the_abort() {
    for is_streamed in [false, true] {
        let logs = Logs::start();
        let client = storing(FakeClient::new([on("resp_1", calls("c1", "local_tool"))]));
        let tools = [refuses("local_tool", "tool abort")];
        let (agent, _, session) = on_service(&client, &tools);
        let agent = agent.chat(Fault::at([2]));
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "tool abort");
        let warnings = logs.warnings().join("\n");
        assert!(
            warnings.contains("Failed to settle dangling function calls"),
            "{warnings}"
        );
        assert_eq!(session.service_id(), Some("resp_1".into()));
    }
}

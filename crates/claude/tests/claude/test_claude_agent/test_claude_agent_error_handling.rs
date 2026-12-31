use agent_framework_core::AgentExt;
use agent_framework_testkit::in_time;

use crate::fake::FakeClaude;

#[tokio::test]
async fn test_handles_empty_response() {
    let fake = FakeClaude::saying([]);
    let answer = in_time(fake.agent().run("Hello")).await.unwrap();
    assert_eq!(answer.messages.len(), 0);
}

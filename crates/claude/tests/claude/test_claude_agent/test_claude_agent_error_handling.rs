use agent_framework_core::AgentExt;
use agent_framework_testkit::in_time;

use serde_json::json;

use crate::fake::{FakeClaude, result};

#[tokio::test]
async fn test_handles_empty_response() {
    // Claude Code always ends a turn with a result. Without one, the answer is not complete.
    let fake = FakeClaude::saying([result("session-123", &json!({}))]);
    let answer = in_time(fake.agent().run("Hello")).await.unwrap();
    assert_eq!(answer.messages.len(), 0);
}

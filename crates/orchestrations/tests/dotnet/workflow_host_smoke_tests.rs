//! `WorkflowHostSmokeTests.cs`

use agent_framework_core::{AgentExt as _, Session};
use agent_framework_testkit::{FakeClient, in_time, saved_history, say};

use crate::handoff::{team, texts};

#[tokio::test]
async fn test_handoffs_as_agent_outgoing_messages_in_history_async() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([say("One Two")]);
        let builder = team([("replay", &client)]).termination_condition(|all| all.len() > 1);
        let workflow = builder.build().unwrap().as_agent().build().unwrap();
        let session = Session::new();
        let run = workflow.run("abc").session(&session);
        let answer = in_time(async {
            if is_streamed {
                return run.stream().finish().await;
            }
            run.await
        });
        let answer = answer.await.unwrap();
        assert_eq!(answer.text(), "One Two");
        let kept = saved_history(&session);
        assert_eq!(kept[0].text(), "abc");
        assert_eq!(texts(&kept[1..]), texts(&answer.messages));
    }
}

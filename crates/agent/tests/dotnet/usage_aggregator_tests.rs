//! The tokens of a run with several model calls.

use agent_framework_agent::ChatAgent;
use agent_framework_core::AgentExt as _;
use agent_framework_core::types::{ChatResponse, UsageDetails};
use agent_framework_testkit::{FakeClient, answer, say, tool};

use crate::support::{call, play};

fn with_usage(mut reply: ChatResponse, usage: UsageDetails) -> ChatResponse {
    reply.usage_details = Some(usage);
    reply
}

/// The second call of four reports nothing, and the others do not report all counts.
#[tokio::test]
async fn accumulate_several_accumulations_updates_aggregate() {
    for is_streamed in [false, true] {
        let ask = |id| answer(vec![call(id, "look")]);
        let first = UsageDetails::new()
            .with(UsageDetails::INPUT, 2)
            .with(UsageDetails::OUTPUT, 3)
            .with(UsageDetails::TOTAL, 5)
            .with("cached", 7);
        let second = UsageDetails::new()
            .with(UsageDetails::INPUT, 11)
            .with(UsageDetails::TOTAL, 16)
            .with("cached", 13)
            .with("audio", 17);
        let third = UsageDetails::new().with(UsageDetails::OUTPUT, 29);
        let client = FakeClient::new([
            with_usage(ask("c1"), first),
            ask("c2"),
            with_usage(ask("c3"), second),
            with_usage(say("done"), third),
        ]);
        let look = tool("look", &[], |_| "seen".to_owned());
        let agent = ChatAgent::builder(client).tools(look).build().unwrap();
        let answer = play(agent.run("go"), is_streamed).await.unwrap();
        let expected = UsageDetails::new()
            .with(UsageDetails::INPUT, 13)
            .with(UsageDetails::OUTPUT, 32)
            .with(UsageDetails::TOTAL, 21)
            .with("cached", 20)
            .with("audio", 17);
        assert_eq!(answer.usage_details, Some(expected));
    }
}

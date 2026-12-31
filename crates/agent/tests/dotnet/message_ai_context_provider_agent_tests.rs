mod around;

use agent_framework_agent::ChatAgent;
use agent_framework_core::AgentExt as _;
use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, Reply, in_time, update};
use futures_util::StreamExt as _;

use crate::support::{Probe, Seen};

#[tokio::test]
async fn run_streaming_async_when_consumer_stops_early_disposes_inner_enumerator_async() {
    let first = update(vec![Content::text("first")]);
    let client = FakeClient::new([Reply::Silent(vec![first])]);
    let seen = Seen::default();
    let agent = ChatAgent::builder(client.clone()).provider(Probe::quiet("waits", &seen));
    let agent = agent.build().unwrap();
    let mut stream = agent.run("Hi").stream();
    in_time(stream.next()).await.unwrap().unwrap();
    assert_eq!(client.open_requests(), 1);
    drop(stream);
    in_time(async {
        while client.open_requests() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert_eq!(seen.take(), ["waits before Hi"]);
}

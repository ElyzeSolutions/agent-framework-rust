//! Answers that arrive in parts. The trace belongs to a response only after its complete end.

use agent_framework_testkit::in_time;
use axum::body::{Body, BodyDataStream};
use bytes::Bytes;
use futures_util::StreamExt as _;
use tower_service::Service as _;

use super::flow::{front, full, order, traces};
use crate::front::{AgentServer, Front};
use crate::site::request;

/// An answer of which only the first part is here.
struct Begun {
    front: Front,
    first: Bytes,
    rest: BodyDataStream,
}

async fn begin(agents: &AgentServer, stream: bool) -> Begun {
    let front = front(agents, &full());
    let asked = request("POST", "/v1/responses").header("content-type", "application/json");
    let asked = asked.body(Body::from(order("resp_1", stream).to_string()));
    let mut router = front.router.clone();
    let answer = in_time(router.call(asked.unwrap())).await.unwrap();
    let mut rest = answer.into_body().into_data_stream();
    let first = in_time(rest.next()).await.unwrap().unwrap();
    Begun { front, first, rest }
}

impl Begun {
    async fn traces(&self) -> u16 {
        self.front.get(&traces("resp_1")).await.status
    }

    /// Reads up to the end. An answer that broke off gives nothing.
    async fn rest(&mut self) -> Option<Vec<u8>> {
        in_time(async {
            let mut all = Vec::new();
            while let Some(part) = self.rest.next().await {
                all.extend_from_slice(&part.ok()?);
            }
            Some(all)
        })
        .await
    }
}

const LENGTH: usize = 2 * 1024 * 1024;

fn large() -> AgentServer {
    let mut agents = AgentServer::waiting();
    agents.length = LENGTH;
    agents
}

#[tokio::test]
async fn copy_response_async_large_body_forwards_prefix_before_returning_id_async() {
    let agents = large();
    let mut begun = begin(&agents, false).await;
    assert_eq!(begun.first, "{\"id\":\"resp_1\",\n");
    agents.go_on();
    let rest = begun.rest().await.unwrap();
    assert_eq!(rest.len(), LENGTH + "\"output\":\"\"}".len());
}

#[tokio::test]
async fn aggregator_large_non_streaming_response_forwards_before_completion_and_then_registers_trace_async()
 {
    let agents = large();
    let mut begun = begin(&agents, false).await;
    assert_eq!(begun.traces().await, 404);
    agents.go_on();
    assert!(begun.rest().await.is_some());
    assert_eq!(begun.traces().await, 200);
}

/// The agent server went away, or the reader did.
#[tokio::test]
async fn copy_response_async_interrupted_body_does_not_return_captured_id_async() {
    let mut agents = AgentServer::default();
    agents.breaks = true;
    let mut begun = begin(&agents, false).await;
    assert_eq!(begun.rest().await, None);
    assert_eq!(begun.traces().await, 404);
}

async fn cancelled(stream: bool) {
    let agents = AgentServer::waiting();
    let begun = begin(&agents, stream).await;
    assert_eq!(agents.open(), 1);
    let Begun { front, rest, .. } = begun;
    drop(rest);
    // The agent server sees the stop too.
    assert_eq!(agents.open(), 0);
    assert_eq!(front.get(&traces("resp_1")).await.status, 404);
}

#[tokio::test]
async fn aggregator_cancelled_non_streaming_response_does_not_register_trace_mapping_async() {
    cancelled(false).await;
}

#[tokio::test]
async fn aggregator_cancelled_streaming_response_does_not_register_trace_mapping_async() {
    cancelled(true).await;
}

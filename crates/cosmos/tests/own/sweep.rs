//! A run ends at each of its steps and at each batch of a save. No later request may have a half of a call and its result.

use std::future::pending;

use agent_framework_cosmos::{CosmosClient, CosmosHistory, RestClient};
use agent_framework_testkit::{
    HistorySweep, SweptPlace, WriteTrouble, WriteTroubles, check_forgotten_calls,
};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};

use crate::support::Fake;

/// The service, with troubles for the batches.
#[derive(Clone)]
struct Troubled {
    fake: Fake,
    troubles: WriteTroubles,
}

impl Transport for Troubled {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let is_batch = request.headers.contains_key("x-ms-cosmos-is-batch-request");
        Box::pin(async move {
            let trouble = is_batch.then(|| self.troubles.next()).flatten();
            let broken = || TransportError::new(TransportErrorKind::Interrupted, "fake");
            if trouble == Some(WriteTrouble::NotWritten) {
                return Err(broken());
            }
            let answer = self.fake.send(request).await;
            match trouble {
                None => answer,
                Some(WriteTrouble::Silence) => pending().await,
                Some(_) => Err(broken()),
            }
        })
    }
}

/// A new container. A batch has so many messages at most, and a load gives so many.
fn place(batch: usize, limit: Option<usize>) -> SweptPlace {
    let fake = Fake::new();
    fake.history_table();
    let troubles = WriteTroubles::default();
    let service = Troubled {
        fake,
        troubles: troubles.clone(),
    };
    SweptPlace::new(&troubles, move || {
        let client = RestClient::over(service.clone());
        let container = client.container("db1", "history").unwrap();
        let mut builder = CosmosHistory::builder().source_id("mem");
        builder = builder.in_container(container).max_batch_size(batch);
        if let Some(limit) = limit {
            builder = builder.max_messages(limit);
        }
        builder.build().unwrap()
    })
}

#[tokio::test(start_paused = true)]
async fn each_request_is_valid_after_a_save_that_ended_between_two_batches() {
    HistorySweep::new(async || place(1, None)).check().await;
}

#[tokio::test(start_paused = true)]
async fn each_request_is_valid_after_a_save_in_one_batch() {
    HistorySweep::new(async || place(100, None)).check().await;
    check_forgotten_calls(async || place(100, None)).await;
}

/// The oldest message of a load can be anywhere: between a call and its result too.
#[tokio::test(start_paused = true)]
async fn each_request_is_valid_when_a_load_gives_only_the_newest_messages() {
    for limit in 1..8 {
        let sweep = HistorySweep::new(async || place(2, Some(limit)));
        sweep.agent(|agent| agent).check().await;
    }
}

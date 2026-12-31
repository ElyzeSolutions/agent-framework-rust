//! A reader of the events that keeps up with a status that has only the last ones.

use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_durable::backend::RunPhase;
use agent_framework_durable::workflow::RoundEvent;
use agent_framework_durable::{Polling, WorkflowClient};
use agent_framework_testkit::in_time;
use futures_util::TryStreamExt as _;
use serde_json::{Value, json};

use crate::bench::{Board, state};

/// The status with the events from `first` on, as one that dropped all before.
fn window(first: usize, last: usize) -> Value {
    let event = |number: usize| {
        let null_value = json!({"type": "null", "value": null});
        json!({
            "iteration": number,
            "event": {
                "type": "executor_invoked",
                "executor_id": format!("executor-{number}"),
                "data": null_value,
            },
        })
    };
    let events: Vec<Value> = (first..=last).map(event).collect();
    json!({"state": "running", "events_dropped": first, "events": events})
}

#[tokio::test]
async fn watch_stream_async_sliding_window_maps_absolute_indices_without_duplicates_or_gaps_async()
{
    let states = [
        (RunPhase::Running, window(0, 2)),
        (RunPhase::Running, window(2, 4)),
        (RunPhase::Running, window(4, 5)),
        (RunPhase::Completed, window(4, 5)),
    ];
    let states = states.map(|(phase, status)| state("instance-1", phase, status));
    let client = WorkflowClient::new(Board::showing(states), "orders").unwrap();
    let client = client.with_polling(Polling::every(Duration::from_millis(1), 3));
    let events: Result<Vec<RoundEvent>> = in_time(client.stream("instance-1").try_collect()).await;
    let shown = events.unwrap().into_iter().map(|one| {
        let event = serde_json::to_value(&one.event).unwrap();
        (one.iteration, event["executor_id"].clone())
    });
    let wanted = (0..6).map(|number| (number, json!(format!("executor-{number}"))));
    assert_eq!(shown.collect::<Vec<_>>(), wanted.collect::<Vec<_>>());
}

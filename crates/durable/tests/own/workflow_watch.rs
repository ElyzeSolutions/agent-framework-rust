//! The handle of a run with a status that another program wrote.

use agent_framework_durable::backend::RunPhase;
use agent_framework_durable::{RunNews, WorkflowClient};
use agent_framework_testkit::in_time;
use agent_framework_workflows::WorkflowEvent;
use futures_util::TryStreamExt as _;
use serde_json::json;

use crate::bench::{Board, state};

#[tokio::test]
async fn a_very_large_number_of_lost_events_is_no_error() {
    let last = json!({"iteration": 0, "event": {"type": "halted", "executor_id": "last"}});
    let status = json!({"events": [last], "events_dropped": usize::MAX});
    let mut end = state("instance-1", RunPhase::Completed, status);
    end.output = Some(json!([]));
    let client = WorkflowClient::new(Board::showing([end]), "orders").unwrap();
    let news = client.attach("instance-1").watch().try_collect::<Vec<_>>();
    let news = in_time(news).await.unwrap();
    assert_eq!(news.len(), 3, "{news:?}");
    let is_shown = |news: &RunNews| matches!(news, RunNews::Event(one) if matches!(one.event, WorkflowEvent::Halted { .. }));
    assert!(is_shown(&news[1]), "{news:?}");
    assert!(matches!(news[2], RunNews::Completed(_)), "{news:?}");
}

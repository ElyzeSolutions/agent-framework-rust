//! Data that another program wrote: the status and the output of a run, and the input of a step.

use agent_framework_durable::backend::RunPhase;
use agent_framework_durable::worker::Fault;
use agent_framework_durable::{RunNews, WorkflowClient};
use agent_framework_testkit::in_time;
use agent_framework_workflows::WorkflowEvent;
use futures_util::TryStreamExt as _;
use serde_json::json;

use crate::bench::{Bench, Board, Todo, pass, single, state};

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

/// An error goes to logs and to other programs, with all that is behind it.
#[tokio::test]
async fn an_error_about_a_wrong_form_does_not_show_the_data() {
    let mut end = state("instance-1", RunPhase::Completed, json!({}));
    end.output = Some(json!([{"type": ["private"], "value": 1}]));
    let client = WorkflowClient::new(Board::showing([end]), "orders").unwrap();
    let output = in_time(client.outputs("instance-1")).await.unwrap_err();

    let mut bench = Bench::new(|| single("orders", &pass("start")));
    let turn = bench.start("orders", "root", json!("go")).await;
    let Todo::Activity { name, input, .. } = turn.only() else {
        panic!("the first step: {turn:?}");
    };
    let mut input = input.clone();
    input["delivery"] = json!("private");
    let Err(Fault::Failed(input)) = bench.activity(name, input).await else {
        panic!("a delivery is no text");
    };

    for error in [output, input] {
        assert!(error.to_string().contains("wrong form"), "{error}");
        let mut next: Option<&dyn std::error::Error> = Some(&error);
        while let Some(error) = next {
            let text = format!("{error} {error:?}");
            assert!(!text.contains("private"), "{text}");
            next = error.source();
        }
    }
}

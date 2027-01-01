//! Data that another program wrote: the status and the output of a run, and the input of a step.

use agent_framework_durable::backend::RunPhase;
use agent_framework_durable::names::child_instance_id;
use agent_framework_durable::worker::Fault;
use agent_framework_durable::{RunNews, WorkflowClient};
use agent_framework_testkit::in_time;
use agent_framework_workflows::WorkflowEvent;
use futures_util::TryStreamExt as _;
use serde_json::json;

use crate::bench::{Bench, Board, Todo, open, pass, single, state};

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

/// A small status can hide an inner run or a request for a time. The question is still the same one.
#[tokio::test]
async fn a_request_that_had_no_room_for_a_time_comes_one_time() {
    let below = child_instance_id("instance-1", "sub", 0).unwrap();
    let top = open("top", "gate");
    let shown = json!({"subworkflows": {"sub": {"0": below.clone()}}, "pending_requests": [top]});
    let hidden = json!({"subworkflows_hidden": 1, "pending_requests_hidden": 1});
    let looks = [&shown, &hidden, &shown].map(|status| (RunPhase::Running, status.clone()));
    let looks = looks.into_iter().chain([(RunPhase::Terminated, json!({}))]);
    let looks = looks.map(|(phase, status)| state("instance-1", phase, status));
    let waits = json!({"pending_requests": [open("inner", "leaf")]});
    let mut inner = state(&below, RunPhase::Running, waits);
    inner.parent = Some("instance-1".to_owned());
    let client = WorkflowClient::new(Board::showing(looks.chain([inner])), "orders").unwrap();
    let news = client.attach("instance-1").watch().try_collect::<Vec<_>>();
    let news = in_time(news).await.unwrap();
    let asked = news.iter().filter_map(|news| match news {
        RunNews::Request(request) => Some(request.request_id.as_str()),
        _ => None,
    });
    assert_eq!(asked.collect::<Vec<_>>(), ["top", "sub~0~inner"]);
}

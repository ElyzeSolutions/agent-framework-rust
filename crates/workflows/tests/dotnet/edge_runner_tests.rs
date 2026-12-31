//! .NET: `EdgeRunnerTests.cs`.

use std::sync::{Arc, Mutex};

use agent_framework_workflows::{
    Context, DataValue, DeliveryStatus, EdgeGroup, EdgeRunner, Executor, RunnerContext,
    WorkflowBuilder, WorkflowMessage,
};
use tokio::sync::Barrier;
use tokio::task::JoinSet;

use super::helpers::forward;

type Lists = Arc<Mutex<Vec<Vec<String>>>>;

/// A fan-in of these sources into an executor that writes down each list, sorted.
fn fan_in(sources: &[&str]) -> (EdgeRunner, Lists) {
    let lists = Lists::default();
    let received = Arc::clone(&lists);
    let handler = move |mut list: Vec<String>, _: Context| {
        list.sort_unstable();
        received.lock().unwrap().push(list);
        std::future::ready(Ok(()))
    };
    let target = Executor::function("target", handler).unwrap();
    let start = forward("start");
    let sources: Vec<Executor> = sources.iter().map(|id| forward(id)).collect();
    let build = WorkflowBuilder::new(&start)
        .fan_out(&start, &sources)
        .fan_in(&sources, &target);
    let workflow = build.build().unwrap();
    let into_target = |group: &&EdgeGroup| {
        group.source_ids().len() == sources.len() && group.target_ids() == ["target"]
    };
    let mut groups = workflow.graph().groups().iter();
    let group = groups.find(into_target).unwrap().clone();
    (EdgeRunner::new(group, workflow.graph()).unwrap(), lists)
}

fn message(text: &str, source: &str) -> WorkflowMessage {
    WorkflowMessage::new(DataValue::new(text.to_owned()), source)
}

#[tokio::test]
async fn test_fan_in_edge_runner_async() {
    let (runner, lists) = fan_in(&["executor1", "executor2"]);
    let context = RunnerContext::new();
    // The second time shows that nothing of the first time is left.
    for _ in 0..2 {
        let one = runner.deliver(message("part1", "executor1"), &context);
        assert_eq!(one.await.unwrap(), DeliveryStatus::Buffered);
        let other = message("part-for-1", "executor2").to("executor1");
        let status = runner.deliver(other, &context).await.unwrap();
        assert_eq!(status, DeliveryStatus::TargetMismatch);
        let two = message("part2", "executor1").to("target");
        let status = runner.deliver(two, &context).await.unwrap();
        assert_eq!(status, DeliveryStatus::Buffered);
        let last = runner.deliver(message("final part", "executor2"), &context);
        assert_eq!(last.await.unwrap(), DeliveryStatus::Delivered);
        let lists = std::mem::take(&mut *lists.lock().unwrap());
        assert_eq!(lists, [["final part", "part1", "part2"]]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_fan_in_edge_runner_concurrent_processing_async() {
    let ids = ["source0", "source1", "source2", "source3"];
    let (runner, lists) = fan_in(&ids);
    let runner = Arc::new(runner);
    let all = ids.map(|id| format!("from {id}"));
    for _ in 0..50 {
        let barrier = Arc::new(Barrier::new(ids.len()));
        let mut work = JoinSet::new();
        for id in ids {
            let (runner, barrier) = (Arc::clone(&runner), Arc::clone(&barrier));
            work.spawn(async move {
                barrier.wait().await;
                let message = message(&format!("from {id}"), id);
                runner
                    .deliver(message, &RunnerContext::new())
                    .await
                    .unwrap()
            });
        }
        let statuses = work.join_all().await;
        let delivered = |status: &&DeliveryStatus| **status == DeliveryStatus::Delivered;
        assert_eq!(statuses.iter().filter(delivered).count(), 1);
        let lists = std::mem::take(&mut *lists.lock().unwrap());
        assert_eq!(lists, [&all]);
    }
}

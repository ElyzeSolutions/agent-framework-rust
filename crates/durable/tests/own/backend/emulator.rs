//! The same work on a real scheduler. The variable `DTS_EMULATOR_PORT` has the port of an emulator on this machine.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_framework_durable::{Backend, Scheduler, Worker};
use agent_framework_testkit::in_time;

use super::orchestrations::{run_to_the_end, tasks};
use super::{signal, until_state};

/// Both tests use the one hub of the emulator, and it gives a worker also the work of the other test.
pub static HUB: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
#[ignore = "needs an emulator of the Durable Task Scheduler; set DTS_EMULATOR_PORT"]
async fn a_run_and_an_entity_work_on_the_emulator() {
    let _alone = HUB.lock().await;
    let port = std::env::var("DTS_EMULATOR_PORT").unwrap().parse().unwrap();
    let scheduler = Scheduler::emulator(port, "default").await.unwrap();
    let calls = Arc::default();
    let worker = Worker::default().start(&scheduler, tasks(&calls)).unwrap();
    // The emulator keeps its data between two tests.
    let total = super::id("total");
    if scheduler.entity(&total).await.unwrap().is_some() {
        scheduler
            .signal(signal("total", "delete", 0))
            .await
            .unwrap();
        until_state(&scheduler, "total", None).await;
    }
    let run = format!("run-{}", std::process::id());
    run_to_the_end(&scheduler, &run).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    until_state(&scheduler, "total", Some("42")).await;
    in_time(worker.stop()).await.unwrap();
}

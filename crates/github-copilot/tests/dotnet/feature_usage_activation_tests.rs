use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, StopToken};
use agent_framework_testkit::in_time;

use crate::common::FakeCopilot;

/// The number is the one of Python: 64, not 75.
fn marked() -> String {
    format!("v1.{:x}", 1_u128 << 64)
}

/// A run that was stopped before its start uses nothing, so here the stop comes while the program starts.
#[tokio::test]
async fn run_async_when_cancelled_activates_microsoft_copilot_async() {
    let process = FreshProcess::start();
    let fake = FakeCopilot::usual().silent("status.get");
    let (agent, stop) = (fake.agent(), StopToken::new());
    let late = async {
        fake.until(|fake| !fake.sent("status.get").is_empty()).await;
        stop.stop("The caller left.");
    };
    let (answer, ()) = tokio::join!(in_time(agent.run("hello").stop(&stop)), late);
    assert_eq!(answer.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(process.token(), Some(marked()));
}

#[tokio::test]
async fn run_streaming_async_is_cold_and_activates_microsoft_copilot_async() {
    let process = FreshProcess::start();
    let fake = FakeCopilot::usual().failing("launch", "no program");
    let agent = fake.agent();
    let stream = agent.run("hello").stream();
    assert_eq!(process.token(), None);
    assert!(in_time(stream.finish()).await.is_err());
    assert_eq!(process.token(), Some(marked()));
}

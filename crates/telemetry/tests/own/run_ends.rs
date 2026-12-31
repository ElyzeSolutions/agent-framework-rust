//! How the span of a run ends when its reader does not read all of it.

use agent_framework_core::telemetry::names;
use agent_framework_core::{AgentExt as _, StopToken};
use agent_framework_testkit::Recorder;
use futures_util::StreamExt as _;

use crate::small_agent::SmallAgent;

const SENSITIVE: &[(&str, &str)] = &[("ENABLE_SENSITIVE_DATA", "true")];

/// The reader goes away: the parts so far count, and it is no error.
#[tokio::test]
async fn a_dropped_run_ends_its_span_with_the_parts_so_far() {
    let recording = Recorder::start();
    let telemetry = recording.telemetry(SENSITIVE).unwrap();
    let stop = StopToken::new();
    let agent = SmallAgent::new();
    let run = agent.run("Hello").value(telemetry);
    let mut stream = run.stop(&stop).stream();
    stream.next().await.unwrap().unwrap();
    drop(stream);
    let span = recording.span("invoke_agent");
    assert!(!span.is_error());
    let messages = span.json(names::OUTPUT_MESSAGES).unwrap();
    assert_eq!(messages[0]["parts"][0]["content"], "Hello");
}

/// The caller stops the run and drops it: that is an error of the run.
#[tokio::test]
async fn a_stopped_run_tells_who_stopped_it() {
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[]).unwrap();
    let stop = StopToken::new();
    let agent = SmallAgent::new();
    let run = agent.run("Hello").value(telemetry);
    let mut stream = run.stop(&stop).stream();
    stream.next().await.unwrap().unwrap();
    stop.stop("user");
    drop(stream);
    let span = recording.span("invoke_agent");
    assert!(span.is_error());
    assert_eq!(span.get(names::ERROR_TYPE).as_deref(), Some("Cancelled"));
}

/// Nobody reads the stream. The run did nothing, so its span has no answer and no error.
#[tokio::test]
async fn a_run_that_nobody_reads_is_no_error() {
    let recording = Recorder::start();
    let telemetry = recording.telemetry(SENSITIVE).unwrap();
    drop(SmallAgent::new().run("Hello").value(telemetry).stream());
    let span = recording.span("invoke_agent");
    assert!(!span.is_error());
    assert_eq!(span.get(names::OUTPUT_MESSAGES), None);
}

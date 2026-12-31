//! `LoggingAgentTests.cs`

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{AgentExt as _, AgentStream};
use agent_framework_telemetry::LoggedAgent;
use tracing::Level;

use crate::small_agent::{SmallAgent, parts};
use crate::support::{lines, read, record};

/// Runs the agent and gives its lines.
async fn told(
    agent: SmallAgent,
    is_sensitive: bool,
    is_streamed: bool,
) -> Vec<(Level, String, String)> {
    let (recording, telemetry) = record(is_sensitive);
    let agent = LoggedAgent::new(agent);
    let run = agent.run("Hello").value(telemetry);
    // The caller gets each error, as without the wrapper.
    let _ = if is_streamed {
        read(run.stream()).await
    } else {
        run.await.map(drop)
    };
    lines(&recording)
}

fn failing(kind: ErrorKind) -> SmallAgent {
    SmallAgent::with(move |_| AgentStream::from_error(Error::new(kind, "Test exception")))
}

fn ends(lines: &[(Level, String, String)], level: Level, texts: &[&str]) {
    assert_eq!(lines.len(), texts.len(), "{lines:?}");
    for (line, text) in lines.iter().zip(texts) {
        assert!(line.1.starts_with("Run of the agent: "), "{line:?}");
        assert!(line.1.ends_with(text), "{line:?}");
    }
    assert_eq!(lines.last().unwrap().0, level);
}

#[tokio::test]
async fn run_async_logs_at_debug_level_async() {
    let lines = told(SmallAgent::new(), false, false).await;
    ends(&lines, Level::DEBUG, &["started.", "completed."]);
    assert!(lines.iter().all(|line| line.0 == Level::DEBUG));
}

#[tokio::test]
async fn run_async_logs_at_trace_level_includes_sensitive_data_async() {
    let lines = told(SmallAgent::new(), true, false).await;
    ends(&lines, Level::TRACE, &["started.", "completed."]);
    assert!(lines[0].2.contains("Hello"));
    assert!(lines[1].2.contains("Agent response"));
}

#[tokio::test]
async fn run_async_on_cancellation_logs_canceled_async() {
    let lines = told(failing(ErrorKind::Cancelled), false, false).await;
    ends(&lines, Level::DEBUG, &["started.", "canceled."]);
}

/// The text of the error is only there with the switch for private data.
#[tokio::test]
async fn run_async_on_exception_logs_failed_async() {
    for is_sensitive in [false, true] {
        let lines = told(failing(ErrorKind::InvalidValue), is_sensitive, false).await;
        ends(&lines, Level::ERROR, &["started.", "failed."]);
        assert!(lines[1].2.contains("InvalidValue"));
        assert_eq!(lines[1].2.contains("Test exception"), is_sensitive);
    }
}

#[tokio::test]
async fn run_streaming_async_logs_at_debug_level_async() {
    let agent = SmallAgent::with(|_| parts(["Test"], None));
    let lines = told(agent, false, true).await;
    ends(&lines, Level::DEBUG, &["started.", "completed."]);
}

#[tokio::test]
async fn run_streaming_async_logs_updates_at_trace_level_async() {
    let agent = SmallAgent::with(|_| parts(["Update 1", "Update 2"], None));
    let lines = told(agent, true, true).await;
    let part = "received a part.";
    ends(
        &lines,
        Level::TRACE,
        &["started.", part, part, "completed."],
    );
}

#[tokio::test]
async fn run_streaming_async_on_cancellation_logs_canceled_async() {
    let lines = told(failing(ErrorKind::Cancelled), false, true).await;
    ends(&lines, Level::DEBUG, &["started.", "canceled."]);
}

#[tokio::test]
async fn run_streaming_async_on_exception_logs_failed_async() {
    let lines = told(failing(ErrorKind::InvalidValue), false, true).await;
    ends(&lines, Level::ERROR, &["started.", "failed."]);
}

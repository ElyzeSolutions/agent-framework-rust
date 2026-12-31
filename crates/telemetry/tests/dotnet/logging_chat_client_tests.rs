//! `ChatCompletion/LoggingChatClientTests.cs`

use agent_framework_core::ChatOptions;
use agent_framework_core::types::Message;
use agent_framework_telemetry::LoggedClient;
use agent_framework_testkit::{FakeClient, Reply, say};
use tracing::Level;

use crate::support::{ask, lines, record, request, said};

async fn told(
    reply: impl Into<Reply>,
    is_sensitive: bool,
    is_streamed: bool,
) -> Vec<(Level, String, String)> {
    let (recording, telemetry) = record(is_sensitive);
    let client = LoggedClient::new(FakeClient::new([reply.into()]));
    let question = vec![Message::user("What's the biggest animal?")];
    let request = request(&telemetry, question, ChatOptions::default(), is_streamed);
    ask(&client, request).await.unwrap();
    lines(&recording)
}

/// .NET shows the messages with the level trace. Here the switch for private data must be on too.
#[tokio::test]
async fn get_response_async_logs_response_invocation_and_completion() {
    let lines = told(say("blue whale"), true, false).await;
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|line| line.0 == Level::TRACE));
    assert!(lines[0].1.ends_with("started.") && lines[0].2.contains("biggest animal"));
    assert!(lines[1].1.ends_with("completed.") && lines[1].2.contains("blue whale"));

    let lines = told(say("blue whale"), false, false).await;
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|line| line.0 == Level::DEBUG));
    assert!(lines[0].1.ends_with("started.") && !lines[0].2.contains("biggest animal"));
    assert!(lines[1].1.ends_with("completed.") && !lines[1].2.contains("blue whale"));
}

#[tokio::test]
async fn get_response_streaming_stream_async_logs_update_received() {
    let answer = || vec![said("blue "), said("whale")];
    let lines = told(answer(), true, true).await;
    assert_eq!(lines.len(), 4);
    assert!(lines[0].1.ends_with("started.") && lines[0].2.contains("biggest animal"));
    assert!(lines[1].1.ends_with("received a part.") && lines[1].2.contains("blue"));
    assert!(lines[2].1.ends_with("received a part.") && lines[2].2.contains("whale"));
    assert!(lines[3].1.ends_with("completed."));

    let lines = told(answer(), false, true).await;
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|line| line.0 == Level::DEBUG));
    assert!(lines[0].1.ends_with("started.") && !lines[0].2.contains("biggest animal"));
    assert!(lines[1].1.ends_with("completed.") && !lines[1].2.contains("whale"));
}

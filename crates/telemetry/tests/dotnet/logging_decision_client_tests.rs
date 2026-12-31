//! `Decisions/LoggingDecisionClientTests.cs`

use agent_framework_core::BoxFuture;
use agent_framework_core::decision::{
    DecisionAnswer, DecisionClient, DecisionOptions, DecisionQuestion, DecisionRequest,
    DecisionResponse,
};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_telemetry::LoggedDecisionClient;
use tracing::Level;

use crate::support::{lines, record};

struct Service(Option<Error>);

impl DecisionClient for Service {
    fn decide<'a>(
        &'a self,
        _: &'a DecisionRequest,
        _: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        Box::pin(async {
            if let Some(error) = &self.0 {
                return Err(error.clone());
            }
            let answer = DecisionAnswer::binary("binary", 0.75)?;
            let mut response = DecisionResponse::new(vec![answer]);
            response.model = Some("response-model".to_owned());
            Ok(response)
        })
    }
}

/// The lines about one request.
async fn told(error: Option<Error>, is_sensitive: bool) -> Vec<(Level, String, String)> {
    let (recording, telemetry) = record(is_sensitive);
    let client = LoggedDecisionClient::new(Service(error)).with_telemetry(telemetry);
    let question = DecisionQuestion::binary("binary", "Is it urgent?");
    let request = DecisionRequest::new([question]).unwrap();
    let request = request.contents("sensitive-content");
    let options = DecisionOptions::new().model("request-model");
    let options = options.with("extra_headers", "secret-header");
    let _ = client.decide(&request, &options).await;
    let lines = lines(&recording);
    assert!(lines.iter().all(|line| !line.2.contains("secret-header")));
    lines
}

/// .NET shows the request with the level trace. Here the switch for private data must be on too.
#[tokio::test]
async fn get_decision_async_logs_invocation_and_completion() {
    let lines = told(None, true).await;
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|line| line.0 == Level::TRACE));
    assert!(lines[0].1.ends_with("started.") && lines[0].2.contains("sensitive-content"));
    assert!(lines[0].2.contains("request-model"));
    assert!(lines[1].1.ends_with("completed.") && lines[1].2.contains("response-model"));

    let lines = told(None, false).await;
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|line| line.0 == Level::DEBUG));
    assert!(lines[0].1.ends_with("started.") && !lines[0].2.contains("sensitive-content"));
    assert!(!lines[0].2.contains("request-model"));
    assert!(lines[1].1.ends_with("completed.") && !lines[1].2.contains("response-model"));
}

#[tokio::test]
async fn get_decision_async_logs_cancellation() {
    let stopped = Error::new(ErrorKind::Cancelled, "stopped");
    let lines = told(Some(stopped), false).await;
    assert_eq!(lines.len(), 2);
    assert!(lines[0].1.ends_with("started."));
    assert!(lines[1].1.ends_with("canceled.") && lines[1].0 == Level::DEBUG);
}

#[tokio::test]
async fn get_decision_async_logs_failure() {
    let failed = Error::new(ErrorKind::Integration, "boom");
    let lines = told(Some(failed), false).await;
    assert_eq!(lines.len(), 2);
    assert!(lines[0].1.ends_with("started."));
    assert!(lines[1].1.ends_with("failed.") && lines[1].0 == Level::ERROR);
    // The text of an error can be private.
    assert!(!lines[1].2.contains("boom"));
}

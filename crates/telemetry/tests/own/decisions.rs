//! Log lines about a decision that somebody stopped.

use std::future::pending;

use agent_framework_core::BoxFuture;
use agent_framework_core::decision::{
    DecisionClient, DecisionClientInfo, DecisionOptions, DecisionQuestion, DecisionRequest,
    DecisionResponse,
};
use agent_framework_core::types::Result;
use agent_framework_telemetry::LoggedDecisionClient;
use agent_framework_testkit::Recorder;
use futures_util::FutureExt as _;

struct Silent;

impl DecisionClient for Silent {
    fn decide<'a>(
        &'a self,
        _: &'a DecisionRequest,
        _: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        Box::pin(pending())
    }

    fn info(&self) -> DecisionClientInfo {
        DecisionClientInfo::new("silent")
    }
}

#[tokio::test]
async fn a_caller_that_leaves_is_in_the_log() {
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[("ENABLE_SENSITIVE_DATA", "false")]);
    let client = LoggedDecisionClient::new(Silent).with_telemetry(telemetry.unwrap());
    assert_eq!(client.info().provider.as_deref(), Some("silent"));
    let question = DecisionQuestion::binary("late", "Is the order of Anna late?");
    let request = DecisionRequest::new([question]).unwrap();
    let options = DecisionOptions::new();
    let mut asked = client.decide(&request, &options);
    assert!((&mut asked).now_or_never().is_none());
    drop(asked);
    let lines = recording.lines();
    let texts: Vec<_> = lines.iter().map(|line| line.message.as_str()).collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(texts[0].ends_with("started."), "{texts:?}");
    assert!(texts[1].ends_with("canceled."), "{texts:?}");
    assert!(!recording.everything().contains("Anna"));
}

//! The span of a group of edges.

use agent_framework_testkit::{Recorder, SpanRecord};

use super::*;
use crate::traces::{SECRET, assert_failed, context, foreign, sent_by, telemetry};

const SPAN: u64 = 0x00f0_67aa_0ba9_02b7;

fn single(condition: Option<Condition>) -> EdgeRunner {
    let calls = Calls::default();
    runner(&calls, EdgeGroup::single("source", "one", condition))
}

/// Delivers a message and gives the only span of a group of edges.
async fn traced(runner: &EdgeRunner, message: WorkflowMessage) -> (DeliveryStatus, SpanRecord) {
    let recorder = Recorder::start();
    let status = runner.deliver(message, &context(&recorder)).await.unwrap();
    let span = recorder.span("edge_group.process");
    assert!(span.is_closed && !span.is_error());
    (status, span)
}

#[track_caller]
fn assert_told(span: &SpanRecord, kind: &str, delivered: bool, status: &str) {
    assert_eq!(span.name, format!("edge_group.process {kind}"));
    assert_eq!(span.get("edge_group.type").as_deref(), Some(kind));
    assert_eq!(span.fields["edge_group.delivered"], delivered);
    let told = span.get("edge_group.delivery_status");
    assert_eq!(told.as_deref(), Some(status));
}

#[tokio::test]
async fn test_single_edge_group_tracing_success() {
    let message = sent_by(message(mock("test")), &[SPAN]);
    let (status, span) = traced(&single(None), message).await;
    assert!(status.is_handled());
    assert_told(&span, "SingleEdgeGroup", true, "delivered");
    assert!(span.get("edge_group.id").is_some());
    assert_eq!(span.get("message.source_id").as_deref(), Some("source"));
    assert_eq!(span.get("message.target_id"), None);
    assert_eq!(span.links, [foreign(SPAN)]);
}

#[tokio::test]
async fn test_single_edge_group_tracing_condition_failure() {
    let condition = Condition::new("pass", |message: &MockMessage| message.data == "pass");
    let (status, span) = traced(&single(Some(condition)), message(mock("fail"))).await;
    assert!(status.is_handled());
    let told = "dropped condition evaluated to false";
    assert_told(&span, "SingleEdgeGroup", false, told);
}

#[tokio::test]
async fn test_single_edge_group_tracing_exception_respects_sensitive_data() {
    for sensitive in [true, false] {
        let runner = single(Some(broken(SECRET)));
        let recorder = Recorder::start();
        let context = RunnerContext::new().value(telemetry(&recorder, sensitive));
        let result = runner.deliver(message(mock("fail")), &context).await;
        assert!(result.unwrap_err().to_string().contains(SECRET));
        let span = recorder.span("edge_group.process SingleEdgeGroup");
        assert_told(&span, "SingleEdgeGroup", false, "exception");
        assert_failed(&recorder, &span, "Other", sensitive);
        assert_eq!(recorder.everything().contains(SECRET), sensitive);
    }
}

#[tokio::test]
async fn test_single_edge_group_tracing_type_mismatch() {
    let (status, span) = traced(&single(None), message("invalid_data".to_owned())).await;
    assert!(!status.is_handled());
    assert_told(&span, "SingleEdgeGroup", false, "dropped type mismatch");
}

#[tokio::test]
async fn test_single_edge_group_tracing_target_mismatch() {
    let message = message(mock("test")).to("wrong_target");
    let (status, span) = traced(&single(None), message).await;
    assert!(!status.is_handled());
    assert_told(&span, "SingleEdgeGroup", false, "dropped target mismatch");
    let target = span.get("message.target_id");
    assert_eq!(target.as_deref(), Some("wrong_target"));
}

#[tokio::test]
async fn test_fan_out_edge_group_tracing_success() {
    let runner = runner(&Calls::default(), fan_out(None));
    let message = sent_by(message(mock("test")), &[SPAN]);
    let (status, span) = traced(&runner, message).await;
    assert!(status.is_handled());
    assert_told(&span, "FanOutEdgeGroup", true, "delivered");
    assert!(span.get("edge_group.id").is_some());
    assert_eq!(span.get("message.source_id").as_deref(), Some("source"));
    assert_eq!(span.links, [foreign(SPAN)]);
}

#[tokio::test]
async fn test_fan_out_edge_group_tracing_with_target() {
    let runner = runner(&Calls::default(), fan_out(None));
    let message = sent_by(message(mock("test")).to("one"), &[SPAN]);
    let (status, span) = traced(&runner, message).await;
    assert!(status.is_handled());
    assert_told(&span, "FanOutEdgeGroup", true, "delivered");
    assert_eq!(span.get("message.target_id").as_deref(), Some("one"));
    assert_eq!(span.links, [foreign(SPAN)]);
}

#[tokio::test]
async fn test_fan_in_edge_group_tracing_buffered() {
    let runner = fan_in(&Calls::default().node::<Vec<MockMessage>>("target"));
    let steps = [("one", SPAN, "buffered"), ("two", SPAN + 1, "delivered")];
    for (source, sender, told) in steps {
        let message = sent_by(from(source, mock("test")), &[sender]);
        let (status, span) = traced(&runner, message).await;
        assert!(status.is_handled());
        assert_told(&span, "FanInEdgeGroup", true, told);
        assert_eq!(span.get("message.source_id").as_deref(), Some(source));
        // Only the sender of this message, not the ones of the messages that waited.
        assert_eq!(span.links, [foreign(sender)]);
    }
}

#[tokio::test]
async fn test_fan_in_edge_group_tracing_type_mismatch() {
    let runner = fan_in(&Calls::default().node::<Vec<MockMessage>>("target"));
    let message = from("one", "invalid_data".to_owned());
    let (status, span) = traced(&runner, message).await;
    assert!(!status.is_handled());
    assert_told(&span, "FanInEdgeGroup", false, "dropped type mismatch");
}

#[tokio::test]
async fn test_fan_in_preserves_multiple_trace_contexts_per_message() {
    let calls = Calls::default();
    let runner = fan_in(&calls.node::<Vec<MockMessage>>("target"));
    let recorder = Recorder::start();
    let context = context(&recorder);
    let other = 0xaaaa_aaaa_aaaa_aaaa;
    // The first message is itself the list of a fan-in.
    let first = sent_by(from("one", mock("test")), &[SPAN, other]);
    let second = sent_by(from("two", mock("test")), &[SPAN + 1]);
    for message in [first, second] {
        assert!(
            runner
                .deliver(message, &context)
                .await
                .unwrap()
                .is_handled()
        );
    }
    assert_eq!(calls.take(), ["target"]);
    let span = recorder.span("executor.process target");
    assert_eq!(span.links, [SPAN, other, SPAN + 1].map(foreign));
}

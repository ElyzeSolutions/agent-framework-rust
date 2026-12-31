//! How a stream ends.

use agent_framework_core::AgentStream;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorKind, Result, UsageDetails,
};
use agent_framework_hosting_openai::responses::{ResponseEvents, ResponseHead};
use agent_framework_testkit::{Logs, Recorder};
use futures_util::StreamExt as _;
use serde_json::json;

use super::{
    all_text, ending, events, events_of, general_error, last, piece, refusal, results, stream_of,
    types, with_raw,
};

fn partial() -> Vec<AgentResponseUpdate> {
    vec![piece(None, vec![Content::text("partial")])]
}

/// A stream that gives these contents and then fails.
fn breaking(content: Content, reason: &str) -> AgentStream {
    let error = Error::new(ErrorKind::Agent, reason.to_owned());
    results(vec![Ok(piece(None, vec![content])), Err(error)])
}

mod test_responses_run_helpers {
    use super::*;

    #[tokio::test]
    async fn test_responses_from_streaming_run_emits_failed_when_iteration_raises() {
        let private = r"iterator-secret at C:\sensitive\iterator.py";
        let run = breaking(Content::text("partial"), private);
        let events = events_of(run, ResponseHead::new("resp_new", Some("conv_1"))).await;
        assert_eq!(events[0].name(), "response.created");
        assert!(types(&events).contains(&"response.output_text.delta"));
        let end = events.last().unwrap();
        assert_eq!(end.data()["type"], "response.failed");
        let answer = last(&events);
        assert_eq!(answer["status"], "failed");
        assert_eq!(answer["id"], "resp_new");
        assert_eq!(answer["conversation"], json!({"id": "conv_1"}));
        assert_eq!(answer["error"], general_error());
        assert_eq!(answer["output"][0]["content"][0]["text"], "partial");
        assert!(!all_text(&events).contains("iterator-secret"));
    }

    #[tokio::test]
    async fn test_failed_stream_preserves_partial_marked_refusal() {
        let events = events(breaking(refusal("I cannot help."), "upstream blew up")).await;
        let expected = json!([{"type": "refusal", "refusal": "I cannot help."}]);
        assert_eq!(last(&events)["output"][0]["content"], expected);
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_preserves_final_metadata_and_usage() {
        let run = ending(vec![piece(None, vec![Content::text("hello")])], |answer| {
            let usage = UsageDetails::new()
                .with(UsageDetails::INPUT, 5)
                .with(UsageDetails::OUTPUT, 1)
                .with(UsageDetails::TOTAL, 6)
                .with(UsageDetails::CACHE_READ, 0)
                .with(UsageDetails::CACHE_CREATION, 0)
                .with(UsageDetails::REASONING, 0);
            let mut answer = AgentResponse {
                usage_details: Some(usage),
                ..answer
            };
            let metadata = json!({"source": "stream"});
            answer
                .additional_properties
                .insert("metadata".to_owned(), metadata);
            Ok(answer)
        });
        let events = events(run).await;
        assert_eq!(last(&events)["metadata"], json!({"source": "stream"}));
        assert_eq!(last(&events)["usage"]["total_tokens"], 6);
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_emits_matching_terminal_event() {
        for status in ["completed", "incomplete", "failed"] {
            let pieces = vec![piece(None, vec![Content::text("hello")])];
            let events = events(ending(pieces, with_raw(json!({"status": status})))).await;
            let end = events.last().unwrap();
            assert_eq!(end.name(), format!("response.{status}"));
            assert_eq!(end.data()["type"], format!("response.{status}"));
            assert_eq!(last(&events)["status"], status);
        }
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_preserves_failed_transport_error() {
        let error = json!({"code": "server_error", "message": "provider failed"});
        let raw = json!({"response": {"status": "failed", "error": error}});
        let events = events(ending(partial(), with_raw(raw))).await;
        assert_eq!(events.last().unwrap().name(), "response.failed");
        assert_eq!(last(&events)["error"], error);
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_rejects_nonterminal_final_status() {
        for status in ["in_progress", "queued"] {
            let events = events(ending(partial(), with_raw(json!({"status": status})))).await;
            assert_eq!(events.last().unwrap().name(), "response.failed");
            assert_eq!(last(&events)["status"], "failed");
            assert_eq!(last(&events)["error"], general_error());
        }
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_emits_failed_when_finalizer_raises() {
        let fail = |_: AgentResponse| -> Result<AgentResponse> {
            let text = r"finalizer-secret at C:\sensitive\finalizer.py";
            Err(Error::new(ErrorKind::Agent, text))
        };
        let events = events(ending(partial(), fail)).await;
        assert_eq!(events[0].name(), "response.created");
        assert!(types(&events).contains(&"response.output_text.delta"));
        assert_eq!(events.last().unwrap().name(), "response.failed");
        assert_eq!(last(&events)["status"], "failed");
        assert_eq!(last(&events)["error"], general_error());
        assert!(!all_text(&events).contains("finalizer-secret"));
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_sanitizes_projection_failures() {
        // A picture that stands alone has no form, and its address can be private.
        let private = "https://projection-secret.example/cat.png";
        let picture = Content::uri(private, Some("image/png")).unwrap();
        let run = stream_of(vec![
            piece(None, vec![Content::text("partial")]),
            piece(None, vec![picture]),
        ]);
        let events = events_of(run, ResponseHead::new("resp_projection", None)).await;
        assert_eq!(events.last().unwrap().name(), "response.failed");
        assert!(types(&events).contains(&"response.output_text.delta"));
        assert_eq!(last(&events)["id"], "resp_projection");
        assert_eq!(last(&events)["error"], general_error());
        assert_eq!(last(&events)["output"][0]["content"][0]["text"], "partial");
        assert!(!all_text(&events).contains("projection-secret"));
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_failure_diagnostics_respect_sensitive_data() {
        for (switch, shows) in [("false", false), ("true", true)] {
            let logs = Logs::start();
            let telemetry = Recorder::start()
                .telemetry(&[
                    ("ENABLE_INSTRUMENTATION", "true"),
                    ("ENABLE_SENSITIVE_DATA", switch),
                ])
                .unwrap();
            let head = ResponseHead::new("resp_diagnostics", None);
            let run = breaking(Content::text("partial"), "diagnostic-secret");
            let events = ResponseEvents::new(head)
                .with_telemetry(telemetry)
                .read(run);
            let events: Vec<_> = events.collect().await;
            assert!(!all_text(&events).contains("diagnostic-secret"));
            let lines = logs.lines().into_iter().map(|(_, text)| text);
            let lines: Vec<_> = lines
                .filter(|text| text.contains("resp_diagnostics"))
                .collect();
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert!(lines[0].contains("response_id=resp_diagnostics"));
            assert!(lines[0].contains("error_type=Agent"));
            assert_eq!(lines[0].contains("diagnostic-secret"), shows);
        }
    }
}

use agent_framework_declarative::HttpRequestResult;
use agent_framework_testkit::Logs;
use serde_json::json;

use super::{URL, fails, run};
use crate::support::http::Stub;

/// What a program shows of an error: its text, its causes and its form for a developer.
fn shown(error: &agent_framework_core::types::Error) -> String {
    let first: &dyn std::error::Error = error;
    let causes = std::iter::successors(Some(first), |error| error.source());
    let causes: Vec<_> = causes.map(ToString::to_string).collect();
    format!("{error} {error:?} {}", causes.join(" "))
}

/// There is no AG-UI here. So the test looks at all that such a host could send: the error, its causes, and the logs.
#[tokio::test]
async fn test_http_response_is_not_published_in_agui_errors() {
    const PRIVATE: &str = "SYNTHETIC_UNPUBLISHED_RESPONSE";
    let logs = Logs::start();
    for (status, body) in [(403, PRIVATE), (500, PRIVATE), (403, "Access denied")] {
        let stub = Stub::new(HttpRequestResult::new(status, body));
        let shown = shown(&fails(stub.clone(), json!({})).await);
        assert_eq!(stub.got().len(), 1);
        assert!(shown.contains(URL), "{shown}");
        assert!(shown.contains(&format!("status code {status}")), "{shown}");
        assert!(!shown.contains(body), "{shown}");
    }
    let ran = run(Stub::ok(PRIVATE), json!({})).await;
    assert_eq!(ran.outputs(), [""; 0]);
    assert!(!format!("{:?}", logs.lines()).contains(PRIVATE));
}

mod test_error_handling {
    use std::io;

    use agent_framework_core::types::{Error, ErrorKind};
    use agent_framework_declarative::HttpRequestResult;
    use agent_framework_transport::{TransportError, TransportErrorKind};
    use serde_json::json;

    use super::super::{URL, fails};
    use super::shown;
    use crate::support::http::Stub;

    #[tokio::test]
    async fn test_non_2xx_error_omits_body_but_preserves_status() {
        const PRIVATE: &str = "SYNTHETIC_PRIVATE_BODY";
        let bodies = [
            PRIVATE.to_owned(),
            format!(r#"{{"detail":"{PRIVATE}"}}"#),
            PRIVATE.to_owned() + &"A".repeat(1000),
            format!("{PRIVATE}\r\nsecond line\tend"),
            String::new(),
        ];
        for status in [403, 500] {
            for body in &bodies {
                let stub = Stub::new(HttpRequestResult::new(status, body.as_str()));
                let error = fails(stub.clone(), json!({})).await;
                assert_eq!(stub.got().len(), 1);
                let text = error.to_string();
                assert!(text.contains(&status.to_string()), "{text}");
                assert!(text.contains(URL), "{text}");
                assert!(!shown(&error).contains(PRIVATE), "{text}");
                for other in ["Body:", "[truncated]", "\r", "\n", "\t"] {
                    assert!(!text.contains(other), "{text}");
                }
            }
        }
    }

    #[tokio::test]
    async fn test_non_2xx_empty_body_omits_body_section() {
        let stub = Stub::new(HttpRequestResult::new(404, ""));
        let error = fails(stub, json!({})).await.to_string();
        assert!(error.contains("404"), "{error}");
        assert!(!error.contains("Body:"), "{error}");
    }

    #[tokio::test]
    async fn test_timeout_exception_becomes_declarative_action_error() {
        let error = Error::new(ErrorKind::TimedOut, "timeout");
        let error = fails(Stub::failing(error), json!({})).await;
        assert_eq!(error.kind(), ErrorKind::Workflow);
        assert!(error.to_string().contains("timed out"), "{error}");
    }

    #[tokio::test]
    async fn test_stdlib_timeout_error_becomes_declarative_action_error() {
        let clock = Error::other(io::Error::new(io::ErrorKind::TimedOut, "clock"));
        let sent = TransportError::new(TransportErrorKind::TimedOut, "clock");
        for error in [clock, Error::other(sent)] {
            let error = fails(Stub::failing(error), json!({})).await;
            assert_eq!(error.kind(), ErrorKind::Workflow);
            assert!(error.to_string().contains("timed out"), "{error}");
        }
    }

    #[tokio::test]
    async fn test_transport_error_becomes_declarative_action_error() {
        let error = TransportError::new(TransportErrorKind::Connect, "dns failure");
        let error = fails(Stub::failing(Error::other(error)), json!({})).await;
        let text = error.to_string();
        assert!(text.contains("failed"), "{text}");
        assert!(text.contains(URL), "{text}");
        assert!(shown(&error).contains("dns failure"));
    }

    #[tokio::test]
    async fn test_generic_exception_from_custom_handler_wrapped() {
        let error = Error::other("custom transport blew up");
        let error = fails(Stub::failing(error), json!({})).await;
        let text = error.to_string();
        assert!(text.contains("failed: Other"), "{text}");
        assert!(text.contains(URL), "{text}");
    }

    #[tokio::test]
    async fn test_cancelled_error_propagates_unchanged() {
        let error = Error::new(ErrorKind::Cancelled, "the user stopped it");
        let error = fails(Stub::failing(error), json!({})).await;
        assert_eq!(error.kind(), ErrorKind::Cancelled);
        assert_eq!(error.to_string(), "the user stopped it");
    }
}

mod test_build_time_validation {
    use agent_framework_declarative::WorkflowFactory;
    use serde_json::json;

    use super::super::{definition, factory};
    use crate::support::http::Stub;

    #[test]
    fn test_missing_url_fails_validation() {
        let bad = json!({"name": "no_url", "actions": [{"kind": "HttpRequestAction", "id": "x"}]});
        let workflow = factory(Stub::ok("")).workflow_from_value(&bad.into());
        let error = workflow.unwrap_err().to_string();
        assert!(error.contains("url"), "{error}");
    }

    #[test]
    fn test_missing_handler_fails_at_build() {
        let workflow = WorkflowFactory::new().workflow_from_value(&definition(json!({})).into());
        let error = workflow.unwrap_err().to_string();
        assert!(error.contains("http_request_handler"), "{error}");
    }
}

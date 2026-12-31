//! `packages/openai/tests/openai/test_exceptions.py`.

use agent_framework_core::types::ErrorKind;
use agent_framework_openai::response::{ContentFilterError, ContentFilterSeverity, service_error};
use http::{HeaderMap, StatusCode};
use serde_json::json;

#[test]
fn test_content_filter_exception_codes() {
    let cases = [
        (
            json!("ResponsibleAIPolicyViolation"),
            "ResponsibleAIPolicyViolation",
        ),
        (json!("ContentFiltered"), "ContentFiltered"),
        (json!("FutureContentFilterCode"), "Unknown"),
        // The field is not there.
        (json!(null), "ResponsibleAIPolicyViolation"),
    ];
    for (code, expected) in cases {
        let mut inner = json!({
            "content_filter_result": {"violence": {"filtered": true, "severity": "medium"}},
        });
        if !code.is_null() {
            inner["code"] = code;
        }
        let body = json!({"error": {
            "code": "content_filter",
            "message": "The prompt was filtered",
            "param": "input",
            "innererror": inner,
        }});

        let body = body.to_string();
        let error = service_error(StatusCode::BAD_REQUEST, &HeaderMap::new(), body.as_bytes());

        assert_eq!(error.kind(), ErrorKind::ChatClientContentFilter);
        let filter: &ContentFilterError = error.detail().unwrap();
        assert_eq!(filter.code.as_str(), expected);
        assert_eq!(filter.param.as_deref(), Some("input"));
        let violence = &filter.results["violence"];
        assert_eq!(violence.severity, ContentFilterSeverity::Medium);
        assert!(violence.filtered);
    }
}

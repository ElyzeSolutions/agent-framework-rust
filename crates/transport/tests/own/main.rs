//! Request diagnostics.
#![cfg(test)]

use agent_framework_transport::TransportRequest;
use http::Method;

#[test]
#[ignore = "finding 6"]
fn review_request_debug_omits_query_values() {
    let request = TransportRequest::new(Method::GET, "responses?sig=private-value", "");
    assert!(!format!("{request:?}").contains("private-value"));
}

#[test]
#[ignore = "finding 7"]
fn review_response_debug_omits_cookies() {
    use agent_framework_transport::{Body, TransportResponse};
    use http::{HeaderMap, HeaderValue, StatusCode, header::SET_COOKIE};
    let mut headers = HeaderMap::new();
    headers.insert(
        SET_COOKIE,
        HeaderValue::from_static("session=private-value"),
    );
    let response = TransportResponse::new(StatusCode::OK, headers, Body::full(""));
    assert!(!format!("{response:?}").contains("private-value"));
}

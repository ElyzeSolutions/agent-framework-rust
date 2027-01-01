//! What `Debug` shows of a request and of an answer, the form, and the tokens.
#![cfg(test)]

mod form;
mod tenants;
mod tokens;

use agent_framework_transport::{Body, TransportRequest, TransportResponse, has_media_type};
use http::header::{AUTHORIZATION, CONTENT_TYPE, SET_COOKIE};
use http::{HeaderMap, HeaderValue, Method, StatusCode};

const SECRET: &str = "private-value";

fn headers() -> HeaderMap {
    HeaderMap::from_iter(
        [AUTHORIZATION, SET_COOKIE].map(|name| (name, HeaderValue::from_static(SECRET))),
    )
}

#[test]
fn a_request_shows_no_value_of_a_header_or_a_query() {
    for (path, shown) in [
        ("responses/resp_1", "\"responses/resp_1\""),
        ("responses?sig=private-value", "\"responses?***\""),
        ("responses#private-value", "\"responses?***\""),
    ] {
        let mut request = TransportRequest::new(Method::GET, path, SECRET);
        request.headers = headers();
        let text = format!("{request:?}");
        assert!(!text.contains(SECRET), "{text}");
        assert!(text.contains(shown), "{text}");
        assert!(text.contains("authorization"), "{text}");
    }
}

#[test]
fn an_answer_shows_no_value_of_a_header() {
    let response = TransportResponse::new(StatusCode::OK, headers(), Body::full(SECRET));
    let text = format!("{response:?}");
    assert!(!text.contains(SECRET), "{text}");
    assert!(text.contains("set-cookie"), "{text}");
}

#[test]
fn a_media_type_can_have_large_letters_and_parameters() {
    let has = |value: &'static str| {
        let headers = HeaderMap::from_iter([(CONTENT_TYPE, HeaderValue::from_static(value))]);
        has_media_type(&headers, "application/json")
    };
    assert!(has("application/json"));
    assert!(has("Application/JSON ; charset=utf-8"));
    assert!(!has("application/json-seq"));
    assert!(!has("text/plain; x=application/json"));
    assert!(!has_media_type(&HeaderMap::new(), "application/json"));
}

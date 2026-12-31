//! `ClientHeadersExtensionsTests.cs`: headers of one call.

use agent_framework_core::types::ErrorKind;
use http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::json;

use crate::requests::{Service, builder, client_of, hello, open, send};

#[test]
fn client_headers_policy_stamps_with_set_overwrites_pre_existing_header_async() {
    let service = Service::new();
    let seen = service.clone();
    let first = HeaderMap::from_iter([(
        HeaderName::from_static("x-client-end-user-id"),
        HeaderValue::from_static("initial"),
    )]);
    let builder = builder().model("test-model").api_key("test-key");
    let builder = builder.headers(first).connect_with(|_| Ok(service));
    let headers = json!({"extra_headers": {"X-Client-End-User-Id": "alice"}});
    let _ = send(&builder.build().unwrap(), hello(open(headers)));
    let sent = seen.request().headers;
    let values: Vec<_> = sent.get_all("x-client-end-user-id").iter().collect();
    assert_eq!(values, ["alice"]);
}

/// Nothing is sent, and the error does not show the text, because it can be private.
fn refused(name: &str, value: &str) {
    let service = Service::new();
    let headers = json!({"extra_headers": {"x-client-first": "first", name: value}});
    let error = send(&client_of(&service), hello(open(headers))).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    let text = format!("{error} {error:?}");
    assert!(!text.contains("x-client") && !text.contains("private"));
    assert!(service.requests().is_empty());
}

#[test]
fn client_headers_policy_rejects_prohibited_header_name_character_without_mutating_request_async() {
    for prohibited in ["\0", "\r", "\n"] {
        refused(&format!("x-client-safe{prohibited}suffix"), "private");
    }
}

#[test]
fn client_headers_policy_rejects_prohibited_header_value_character_without_mutating_request_async()
{
    for prohibited in ["\0", "\r", "\n"] {
        refused("x-client-invalid", &format!("private{prohibited}after"));
    }
}

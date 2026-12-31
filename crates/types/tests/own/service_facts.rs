//! The facts of a service that a log may always have.

use agent_framework_types::ServiceFacts;

#[test]
fn the_text_has_what_is_there() {
    let all = ServiceFacts::new(429)
        .with_code(Some("rate_limit_exceeded"))
        .with_request_id(Some("req-7"));
    assert_eq!(
        all.to_string(),
        "status 429, code rate_limit_exceeded, request req-7"
    );
    assert_eq!(ServiceFacts::new(500).to_string(), "status 500");
    assert_eq!(ServiceFacts::new(None).to_string(), "");
    assert_eq!(all.status(), Some(429));
    assert_eq!(all.code(), Some("rate_limit_exceeded"));
    assert_eq!(all.request_id(), Some("req-7"));
}

#[test]
fn a_sentence_is_no_code_and_no_id() {
    let long = "x".repeat(129);
    for text in [
        "",
        "a word",
        "a\nb",
        "Zürich",
        "mail@example.com",
        "a:b",
        "a.b",
        &long,
    ] {
        let facts = ServiceFacts::default().with_code(Some(text));
        assert_eq!(
            facts.with_request_id(Some(text)),
            ServiceFacts::default(),
            "{text:?}"
        );
    }
    let longest = "x".repeat(128);
    let facts = ServiceFacts::default().with_code(Some(&longest));
    assert_eq!(facts.code(), Some(longest.as_str()));
}

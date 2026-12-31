use agent_framework_core::decision::{DecisionQuestion, DecisionRequest};
use agent_framework_core::types::{Content, ErrorKind};
use serde_json::{Value, json};

use crate::decisions::{IMAGE, TICKET, image, request};

fn one_question() -> DecisionRequest {
    DecisionRequest::new([DecisionQuestion::binary("q", "Question?")]).unwrap()
}

fn round_trip(request: &DecisionRequest) -> (Value, DecisionRequest) {
    let json = serde_json::to_string(request).unwrap();
    let read = serde_json::from_str(&json).unwrap();
    (serde_json::from_str(&json).unwrap(), read)
}

#[test]
fn constructor_requires_nonempty_unique_questions() {
    let question = DecisionQuestion::binary("q", "Question?");
    let request = DecisionRequest::new([question.clone()]).unwrap();
    assert_eq!(request.questions(), std::slice::from_ref(&question));
    assert_eq!(request.state, None);
    assert_eq!(request.contents, []);

    let error = DecisionRequest::new([]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let again = DecisionQuestion::binary("q", "Again?");
    let error = DecisionRequest::new([question, again]).unwrap_err();
    assert!(error.message().contains("'q'"));
    // The same rules count for a request that comes from JSON.
    serde_json::from_value::<DecisionRequest>(json!({"questions": []})).unwrap_err();
}

#[test]
fn state_clones_value_and_distinguishes_absent_from_json_null() {
    let request = one_question().state(json!({"subject": "Refund"})).unwrap();
    assert_eq!(request.state.unwrap()["subject"], "Refund");
    let nothing: Option<String> = None;
    let request = one_question().state(nothing).unwrap();
    assert_eq!(request.state, Some(Value::Null));
    assert_eq!(one_question().state, None);
}

/// A client says which inputs it cannot use.
#[test]
fn request_allows_incomplete_inputs_because_providers_validate_at_execution() {
    let nothing: Vec<Content> = Vec::new();
    let request = one_question().contents(nothing);
    assert_eq!(request.state, None);
    assert_eq!(request.contents, []);
}

#[test]
fn json_round_trips_multimodal_requests_using_default_options() {
    let contents = vec![
        Content::text("Customer message"),
        image(),
        Content::uri("https://example.com/receipt.jpg", Some("image/jpeg")).unwrap(),
        Content::data(IMAGE, "application/octet-stream"),
    ];
    let request = request().contents(contents);
    let (json, read) = round_trip(&request);
    assert_eq!(read, request);
    assert_eq!(json["state"]["priority"], 3);
    assert_eq!(json["contents"][2]["media_type"], "image/jpeg");
    assert_eq!(read.contents[3].bytes().unwrap(), Some(IMAGE.to_vec()));
    let ids: Vec<_> = read
        .questions()
        .iter()
        .map(|question| &question.id)
        .collect();
    assert_eq!(ids, ["binary", "choice", "score"]);
}

#[test]
fn json_round_trips_state_only_and_contents_only_requests() {
    let state_only = one_question().state(TICKET).unwrap();
    let (json, read) = round_trip(&state_only);
    assert_eq!(json["state"]["subject"], "Refund");
    assert_eq!(read, state_only);

    let contents_only = one_question().contents(image());
    let (json, read) = round_trip(&contents_only);
    assert_eq!(json.get("state"), None);
    assert_eq!(read, contents_only);
}

#[test]
fn json_writes_explicit_null_state_and_reads_it_as_absent() {
    let request = one_question().state(Value::Null).unwrap();
    let (json, read) = round_trip(&request);
    assert_eq!(json.get("state"), Some(&Value::Null));
    assert_eq!(read.state, None);
}

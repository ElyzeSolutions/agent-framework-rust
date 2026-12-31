use agent_framework_core::decision::{
    DecisionAnswer, DecisionKind, DecisionResponse, DecisionValue, UnansweredReason,
};
use agent_framework_core::types::{ErrorKind, UsageDetails};
use serde_json::{Value, json};

use crate::decisions::mixed_response;

#[test]
fn get_answer_returns_mixed_answered_and_unanswered_answers() {
    let response = mixed_response();
    let unanswered = response.answer("score").unwrap();
    assert_eq!(unanswered.kind(), DecisionKind::Score);
    let expected = DecisionValue::Unanswered {
        kind: DecisionKind::Score,
        reason: Some(UnansweredReason::refusal()),
    };
    assert_eq!(*unanswered.value(), expected);
    let choice = response.answer("choice").unwrap();
    assert_eq!(choice.kind(), DecisionKind::Choice);
    let error = response.answer("missing").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("'missing'"));
}

#[test]
fn json_round_trips_mixed_responses_preserving_order_and_kind() {
    let mut response = mixed_response();
    response.model = Some("model".to_owned());
    response.usage = Some(UsageDetails::new().with(UsageDetails::INPUT, 10));
    let properties = &mut response.answers[0].additional_properties;
    properties.insert("confidence".to_owned(), "high".into());

    let json = serde_json::to_string(&response).unwrap();
    let read: DecisionResponse = serde_json::from_str(&json).unwrap();
    assert_eq!(read, response);

    let json: Value = serde_json::from_str(&json).unwrap();
    let answers = json!([
        {
            "$type": "binary",
            "questionId": "binary",
            "trueProbability": 0.75,
            "additionalProperties": {"confidence": "high"},
        },
        {
            "$type": "choice",
            "questionId": "choice",
            "selectedCandidateId": "b",
            "probabilities": [{"id": "a", "value": 0.1}, {"id": "b", "value": 0.9}],
        },
        {"$type": "unanswered", "questionId": "score", "kind": "Score", "reason": "refusal"},
    ]);
    assert_eq!(json["answers"], answers);
    assert_eq!(json["modelId"], "model");

    let empty: DecisionResponse = serde_json::from_str("{}").unwrap();
    assert_eq!(empty, DecisionResponse::new(Vec::<DecisionAnswer>::new()));
}

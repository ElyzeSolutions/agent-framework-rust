//! Decisions from JSON that somebody else wrote, and a client behind a pointer.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::decision::{
    DecisionAnswer, DecisionClient, DecisionClientInfo, DecisionKind, DecisionOptions,
    DecisionQuestion, DecisionRequest, DecisionResponse, UnansweredReason,
};
use agent_framework_core::types::Result;
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

fn question() -> Value {
    let text = |text: &str| json!([{"type": "text", "text": text}]);
    json!({
        "$type": "choice",
        "id": "team",
        "candidates": [
            {"id": "a", "description": text("Payments")},
            {"id": "b", "description": text("Defects")},
        ],
    })
}

/// Saved questions get the same checks as new ones.
#[test]
fn a_saved_question_that_makes_no_sense_is_refused() {
    serde_json::from_value::<DecisionQuestion>(question()).unwrap();
    for (place, value) in [
        ("/id", json!(" ")),
        ("/candidates", json!([])),
        ("/candidates/1/id", json!("a")),
        ("/candidates/1/id", json!("")),
        ("/candidates/0/description", json!([])),
        ("/$type", json!("surprise")),
    ] {
        let mut wrong = question();
        *wrong.pointer_mut(place).unwrap() = value;
        let read = serde_json::from_value::<DecisionQuestion>(wrong.clone());
        assert!(read.is_err(), "{wrong}");
        let request = json!({"questions": [wrong]});
        assert!(serde_json::from_value::<DecisionRequest>(request).is_err());
    }
    for questions in [json!([]), json!([question(), question()])] {
        let request = json!({"questions": questions});
        assert!(serde_json::from_value::<DecisionRequest>(request).is_err());
    }
}

#[test]
fn a_saved_answer_with_wrong_numbers_is_refused() {
    let one = json!({"id": "a", "value": 0.5});
    let score = |score: f64| json!({"$type": "score", "questionId": "q", "score": score, "probabilities": []});
    let choice = |probabilities: Value| json!({"$type": "choice", "questionId": "q", "selectedCandidateId": "a", "probabilities": probabilities});
    let binary = |id: &str, value: f64| json!({"$type": "binary", "questionId": id, "trueProbability": value});
    for right in [
        binary("q", 0.0),
        binary("q", 1.0),
        score(7.5),
        choice(json!([one])),
    ] {
        serde_json::from_value::<DecisionAnswer>(right).unwrap();
    }
    for wrong in [
        binary("q", 1.01),
        binary("q", -0.01),
        binary("", 0.5),
        score(-1.0),
        choice(json!([one, one])),
        choice(json!([{"id": "", "value": 0.5}])),
        choice(json!([{"id": "a", "value": 2}])),
        json!({"$type": "unanswered", "questionId": "q", "kind": "Choice", "reason": ""}),
    ] {
        let read = serde_json::from_value::<DecisionAnswer>(wrong.clone());
        assert!(read.is_err(), "{wrong}");
        let response = json!({"answers": [wrong]});
        assert!(serde_json::from_value::<DecisionResponse>(response).is_err());
    }
}

/// A number that is no number is in no JSON, but a program can calculate one.
#[test]
fn an_answer_has_only_real_numbers() {
    for wrong in [f64::NAN, f64::INFINITY] {
        assert!(DecisionAnswer::binary("q", wrong).is_err());
        assert!(DecisionAnswer::choice("q", "a", [("a", wrong)]).is_err());
        assert!(DecisionAnswer::score("q", wrong, [("a", 0.5)]).is_err());
    }
}

/// A header with a credential can be an option of a provider, and an address can have a password.
#[test]
fn debug_shows_no_secret() {
    let options = DecisionOptions::new().with("extra_headers", json!({"x-key": "geheim"}));
    let info = DecisionClientInfo::new("test").url("https://me:geheim@x.test/?key=geheim");
    let shown = format!("{options:?} {info:?}");
    assert!(shown.contains("extra_headers") && shown.contains("x.test"));
    assert!(!shown.contains("geheim"), "{shown}");
}

struct Named;

impl DecisionClient for Named {
    fn decide<'a>(
        &'a self,
        request: &'a DecisionRequest,
        _: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        Box::pin(async move {
            let id = &request.questions()[0].id;
            let refusal = UnansweredReason::refusal();
            let answer = DecisionAnswer::unanswered(id, DecisionKind::Binary, refusal)?;
            Ok(DecisionResponse::new(vec![answer]))
        })
    }

    fn info(&self) -> DecisionClientInfo {
        DecisionClientInfo::new("named")
    }
}

async fn assert_named(client: impl DecisionClient) {
    assert_eq!(client.info().provider.as_deref(), Some("named"));
    let request = DecisionRequest::new([DecisionQuestion::binary("q", "Is it?")]).unwrap();
    let response = in_time(client.decide(&request, &DecisionOptions::new())).await;
    assert_eq!(response.unwrap().answers.len(), 1);
}

#[tokio::test]
async fn a_client_behind_a_pointer_is_the_same_client() {
    assert_named(Arc::new(Named)).await;
    assert_named(Box::new(Named)).await;
    let shared: Arc<dyn DecisionClient> = Arc::new(Named);
    assert_named(shared).await;
}

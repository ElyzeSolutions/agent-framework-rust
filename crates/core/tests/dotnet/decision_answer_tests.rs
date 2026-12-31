use agent_framework_core::decision::{
    DecisionAnswer, DecisionKind, DecisionProbability, DecisionQuestion, DecisionValue,
};
use agent_framework_core::types::ErrorKind;

const NONE: [(&str, f64); 0] = [];

#[test]
fn answers_validate_probabilities_without_requiring_normalization() {
    let choice = DecisionAnswer::choice("choice", "a", [("a", 0.2), ("b", 0.2)]).unwrap();
    assert_eq!(choice.kind(), DecisionKind::Choice);
    let DecisionValue::Choice { selected, .. } = choice.value() else {
        panic!("{choice:?}")
    };
    assert_eq!(selected, "a");

    let wrong = [
        DecisionAnswer::binary("binary", -0.01),
        DecisionAnswer::binary("binary", 1.01),
        DecisionAnswer::binary("binary", f64::NAN),
        DecisionAnswer::binary(" ", 0.5),
        DecisionAnswer::choice("choice", "a", [("a", f64::INFINITY)]),
        DecisionAnswer::choice("choice", "a", [("a", 0.5), ("a", 0.5)]),
        DecisionAnswer::choice("choice", " ", [("a", 0.5)]),
        DecisionAnswer::choice("choice", "a", [("", 0.5)]),
    ];
    for answer in wrong {
        assert_eq!(answer.unwrap_err().kind(), ErrorKind::InvalidValue);
    }
    // The same rules count for an answer that comes from JSON.
    let json = r#"{"$type": "binary", "questionId": "binary", "trueProbability": 1.5}"#;
    serde_json::from_str::<DecisionAnswer>(json).unwrap_err();
}

#[test]
fn answers_accept_partial_distributions_because_fit_is_checked_against_the_question() {
    DecisionAnswer::choice("choice", "a", NONE).unwrap();
    DecisionAnswer::choice("choice", "c", [("a", 0.5), ("b", 0.5)]).unwrap();
    let score = DecisionAnswer::score("score", 7.0, [("low", 0.5), ("high", 0.5)]).unwrap();
    let DecisionValue::Score { score, .. } = score.value() else {
        panic!("{score:?}")
    };
    assert_eq!(*score, Some(7.0));
    DecisionAnswer::score("score", 1.0, NONE).unwrap();
}

#[test]
fn score_answer_computes_expected_score_by_level_id_and_validates_score() {
    let levels = [("low", "Low"), ("medium", "Medium"), ("high", "High")];
    let question = DecisionQuestion::score("score", levels).instructions("How satisfied?");
    let expected = |score: Option<f64>, probabilities: &[(&str, f64)]| {
        let probabilities = probabilities.iter().copied();
        let answer = DecisionAnswer::score("score", score, probabilities).unwrap();
        answer.expected_score(&question).unwrap()
    };
    let is_near = |score: Option<f64>, wanted: f64| (score.unwrap() - wanted).abs() < 1e-10;

    let sorted = [("low", 0.2), ("medium", 0.2), ("high", 0.4)];
    assert!(is_near(expected(Some(1.0), &sorted), 1.25));
    let by_probability = [("high", 0.4), ("low", 0.2), ("medium", 0.2)];
    assert!(is_near(expected(None, &by_probability), 1.25));
    let with_unknown = [("high", 0.5), ("other", 0.5)];
    assert!(is_near(expected(None, &with_unknown), 2.0));
    assert_eq!(expected(None, &[("low", 0.0), ("high", 0.0)]), None);
    assert_eq!(expected(Some(1.0), &NONE), None);

    let answer = DecisionAnswer::score("score", 1.0, sorted).unwrap();
    let other = DecisionQuestion::score("other", levels);
    let error = answer.expected_score(&other).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let binary = DecisionQuestion::binary("score", "Is it?");
    answer.expected_score(&binary).unwrap_err();

    for score in [-1.0, f64::NAN, f64::INFINITY] {
        DecisionAnswer::score("score", score, [("low", 0.5), ("high", 0.5)]).unwrap_err();
    }
    let probability = DecisionProbability::from(("low", 0.5));
    DecisionAnswer::score("score", None, [probability]).unwrap();
}

use agent_framework_core::decision::{
    DecisionForm, DecisionItem, DecisionKind, DecisionQuestion, DecisionRequest,
};
use agent_framework_core::types::{Content, ErrorKind};

use crate::decisions::image;

fn text(text: &str) -> Vec<Content> {
    vec![Content::text(text)]
}

#[test]
fn questions_accept_text_or_content_for_instructions_and_criteria() {
    let binary =
        DecisionQuestion::either("binary", "Urgent", "Not urgent").instructions("Is it urgent?");
    assert_eq!(binary.kind(), DecisionKind::Binary);
    assert_eq!(binary.instructions, text("Is it urgent?"));
    let DecisionForm::Binary {
        true_description, ..
    } = &binary.form
    else {
        panic!("{binary:?}")
    };
    assert_eq!(*true_description, Some(text("Urgent")));

    let descriptions_only = DecisionQuestion::either("binary", "Yes", "No");
    descriptions_only.check().unwrap();
    assert_eq!(descriptions_only.instructions, []);

    let at_address = Content::uri("https://example.com/a.png", Some("image/png")).unwrap();
    let product = vec![Content::text("Product A"), at_address.clone()];
    let choice = DecisionQuestion::choice("choice", [("a", product), ("b", text("Product B"))]);
    let choice = choice.instructions(vec![Content::text("Which product is shown?"), image()]);
    choice.check().unwrap();
    assert_eq!(choice.kind(), DecisionKind::Choice);
    assert_eq!(choice.instructions[1], image());
    let DecisionForm::Choice { candidates } = &choice.form else {
        panic!("{choice:?}")
    };
    assert_eq!(candidates[0].description[1], at_address);
    assert_eq!(candidates[1].description, text("Product B"));

    let score = DecisionQuestion::score(
        "score",
        [
            DecisionItem::new("low", "Low"),
            DecisionItem::new("high", Content::text("High")),
        ],
    );
    score.check().unwrap();
    assert_eq!(score.instructions, []);
    assert_eq!(score.kind(), DecisionKind::Score);
}

#[test]
fn choice_and_score_instructions_are_optional_and_follow_candidates_or_levels() {
    let choice = || DecisionQuestion::choice("choice", [("a", "A"), ("b", "B")]);
    let score = || DecisionQuestion::score("score", [("low", "Low"), ("high", "High")]);
    for question in [choice(), score()] {
        question.check().unwrap();
        assert_eq!(question.instructions, []);
        // An empty text is the same as nothing.
        assert_eq!(question.clone().instructions(" ").instructions, []);
        let none: Vec<Content> = Vec::new();
        assert_eq!(question.clone().instructions(none).instructions, []);
        assert_eq!(question.instructions("Rate").instructions, text("Rate"));
    }
}

#[test]
fn questions_snapshot_content_and_reject_invalid_shapes() {
    let binary = |when_true: Option<&str>, when_false: Option<&str>| {
        DecisionQuestion::new(
            "binary",
            DecisionForm::Binary {
                true_description: when_true.map(text),
                false_description: when_false.map(text),
            },
        )
    };
    let none: [(&str, &str); 0] = [];
    let nothing: Vec<Content> = Vec::new();
    let wrong = [
        (binary(None, None), "needs instructions"),
        (binary(Some("Only true"), None), "needs instructions"),
        (DecisionQuestion::binary(" ", "Instructions"), "an id"),
        (
            binary(Some(""), None).instructions("Instructions"),
            "The true description",
        ),
        (
            binary(None, Some("")).instructions("Instructions"),
            "The false description",
        ),
        (
            DecisionQuestion::either("binary", nothing.clone(), "No").instructions("Instructions"),
            "The true description",
        ),
        (
            DecisionQuestion::either("binary", "Yes", nothing.clone()).instructions("Instructions"),
            "The false description",
        ),
        (DecisionQuestion::choice("choice", none), "needs 1"),
        (
            DecisionQuestion::choice("choice", [("a", "A"), ("a", "Again")]),
            "'a' two times",
        ),
        (
            DecisionQuestion::score("score", [("only", "Only")]),
            "needs 2",
        ),
        (
            DecisionQuestion::score("score", [("x", "X"), ("x", "Again")]),
            "'x' two times",
        ),
        (
            DecisionQuestion::choice("choice", [("a", " ")]),
            "no description",
        ),
        (
            DecisionQuestion::choice("choice", [("a", nothing)]),
            "no description",
        ),
        (DecisionQuestion::choice("choice", [("", "A")]), "no id"),
    ];
    for (question, expected) in wrong {
        let error = question.check().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains(expected), "{error}: {expected}");
        // No client gets such a question.
        DecisionRequest::new([question.clone()]).unwrap_err();
        let json = serde_json::to_string(&question).unwrap();
        serde_json::from_str::<DecisionQuestion>(&json).unwrap_err();
    }
}

#[test]
fn json_round_trips_questions_using_default_options() {
    let questions = [
        DecisionQuestion::either("binary", "Yes", "No").instructions("Is it urgent?"),
        DecisionQuestion::choice(
            "choice",
            [("a", text("A")), ("b", vec![Content::text("B"), image()])],
        ),
        DecisionQuestion::score("score", [("low", "Low"), ("high", "High")]).instructions("Rate"),
    ];
    let json = serde_json::to_value(&questions).unwrap();
    assert_eq!(json[0]["$type"], "binary");
    assert_eq!(json[0]["falseDescription"][0]["text"], "No");
    assert_eq!(json[1]["$type"], "choice");
    assert_eq!(json[1].get("instructions"), None);
    assert_eq!(json[1]["candidates"][1]["id"], "b");
    assert_eq!(json[2]["$type"], "score");
    assert_eq!(json[2]["levels"][0]["id"], "low");
    let read: Vec<DecisionQuestion> = serde_json::from_str(&json.to_string()).unwrap();
    assert_eq!(read, questions);
}

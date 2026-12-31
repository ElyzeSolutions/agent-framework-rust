//! `OpenAIDecisionClientTests.cs`

use agent_framework_core::decision::{
    DecisionClient as _, DecisionKind, DecisionOptions, DecisionQuestion, DecisionValue,
    UnansweredReason,
};
use agent_framework_core::types::{Content, ErrorKind, UsageDetails};
use agent_framework_openai::response::ServiceError;
use http::StatusCode;
use serde_json::{Value, json};

use crate::decisions::{
    MODEL, answers, ask, body_of, builder, client_of, decide, how_much, image, is_it, pairs,
    questions, read, service, which, yes,
};
use crate::requests::{Service, run};

fn text(text: &str) -> Value {
    json!({"type": "input_text", "text": text})
}

const YES: DecisionValue = DecisionValue::Binary {
    true_probability: 1.0,
};

#[test]
fn as_i_decision_client_produces_expected_metadata() {
    let builder = builder().base_url("http://localhost/some/endpoint");
    let client = builder.api_key("key").model(MODEL).build().unwrap();
    let info = client.info();
    assert_eq!(info.provider.as_deref(), Some("openai"));
    assert_eq!(info.url.as_deref(), Some("http://localhost/some/endpoint/"));
    assert_eq!(info.default_model.as_deref(), Some(MODEL));
    let kinds = [
        DecisionKind::Binary,
        DecisionKind::Choice,
        DecisionKind::Score,
    ];
    assert_eq!(info.supported_kinds.unwrap(), kinds);
}

/// .NET also keeps the answer of the service next to ours. In Rust a decision has no raw value, as an embedding.
#[test]
fn get_decision_async_maps_request_and_response() {
    let pixel = Content::data([0x89, 0x50, 0x4E, 0x47], "image/png");
    let body = include_str!("open_ai_decision_client_tests/answer.json");
    let service = service(&serde_json::from_str(body).unwrap());
    let categories = [
        ("billing", "Payments and invoices."),
        ("shipping", "Delivery and tracking."),
        ("other", "Anything else."),
    ];
    let levels = [
        ("low", "Can wait."),
        ("medium", "Soon."),
        ("high", "Immediately."),
    ];
    let damaged =
        DecisionQuestion::either("damaged", "Damage is visible.", "No damage is visible.");
    let request = questions([
        damaged.instructions("The photo shows a damaged package."),
        DecisionQuestion::choice("category", categories).instructions([
            Content::text("Which category best describes the ticket?"),
            image("https://example.com/reference.png", "high"),
        ]),
        DecisionQuestion::score("urgency", levels).instructions("How urgent is the ticket?"),
    ]);
    let request = request
        .state(json!({"ticket": "My package never arrived."}))
        .unwrap()
        .contents([
            Content::text("Evaluate the ticket and the photo."),
            pixel,
            image("https://example.com/photo.png", "low"),
        ]);

    let response = decide(&service, &request).unwrap();

    let sent = include_str!("open_ai_decision_client_tests/request.json");
    let sent: Value = serde_json::from_str(sent).unwrap();
    assert_eq!(service.body(), sent);
    assert_eq!(service.request().path, "decisions");
    assert_eq!(response.model.as_deref(), Some(MODEL));
    let [binary, choice, score] = <[_; 3]>::try_from(response.answers).unwrap();
    assert_eq!(binary.question_id(), "damaged");
    let expected = DecisionValue::Binary {
        true_probability: 0.25,
    };
    assert_eq!(*binary.value(), expected);
    assert_eq!(choice.selected::<String>().unwrap(), "shipping");
    let expected = [("shipping", 0.9), ("billing", 0.1)];
    assert_eq!(pairs(choice.value()), expected);
    assert_eq!(choice.additional_properties["confidence"], 0.8);
    let DecisionValue::Score { score: place, .. } = score.value() else {
        panic!("{score:?}");
    };
    assert_eq!(*place, Some(1.9));
    let expected = [("low", 0.0), ("medium", 0.1), ("high", 0.9)];
    assert_eq!(pairs(score.value()), expected);
    assert_eq!(score.additional_properties["confidence"], 0.95);
    let usage = response.usage.unwrap();
    for (name, count) in [
        (UsageDetails::INPUT, 428),
        (UsageDetails::OUTPUT, 3),
        (UsageDetails::TOTAL, 431),
        (UsageDetails::CACHE_READ, 12),
        (UsageDetails::REASONING, 2),
    ] {
        assert_eq!(usage.get(name), Some(count), "{name}");
    }
}

#[test]
fn get_decision_async_refusal_maps_to_unanswered_answer() {
    let safe = DecisionQuestion::binary("safe", "The content is safe.");
    let answer = read(safe, json!([{"type": "refusal", "name": "safe"}])).unwrap();
    assert_eq!(answer.question_id(), "safe");
    let expected = DecisionValue::Unanswered {
        kind: DecisionKind::Binary,
        reason: Some(UnansweredReason::refusal()),
    };
    assert_eq!(*answer.value(), expected);
}

/// .NET takes the option as a part of an object of the SDK, Rust takes it by its name.
#[test]
fn get_decision_async_uses_model_from_options_and_raw_representation_factory() {
    let service = yes();
    let client = builder().transport(service.clone()).build().unwrap();
    let options = DecisionOptions::new()
        .model("from-options")
        .with("prompt_cache_key", "cache-key");
    let response = run(client.decide(&ask(is_it()), &options)).unwrap();
    let mut expected = body_of(json!([text("input")]));
    expected["model"] = "from-options".into();
    expected["prompt_cache_key"] = "cache-key".into();
    assert_eq!(service.body(), expected);
    assert_eq!(*response.answers[0].value(), YES);
}

#[test]
fn get_decision_async_maps_state_by_json_kind() {
    let delivered = json!({"status": "delivered"});
    for (state, part) in [
        (
            delivered.clone(),
            json!({"type": "input_json", "data": [delivered]}),
        ),
        (
            json!("The order arrived late."),
            text("The order arrived late."),
        ),
        (json!([1, 2]), text("[1,2]")),
        (json!(42), text("42")),
        (Value::Null, text("null")),
    ] {
        let service = yes();
        let response = decide(&service, &ask(is_it()).state(state).unwrap()).unwrap();
        assert_eq!(service.body(), body_of(json!([part, text("input")])));
        assert_eq!(*response.answers[0].value(), YES);
    }
}

#[test]
fn get_decision_async_no_state_or_contents_throws_without_calling_service() {
    let service = yes();
    for request in [
        questions([is_it()]),
        questions([is_it()]).contents(Vec::<Content>::new()),
    ] {
        let error = decide(&service, &request).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
    assert!(service.requests().is_empty());
}

#[test]
fn get_decision_async_state_only_or_contents_only_sends_input() {
    let delivered = json!({"status": "delivered"});
    let state = |state: &Value| questions([is_it()]).state(state).unwrap();
    for (request, part) in [
        (
            state(&delivered),
            json!({"type": "input_json", "data": [delivered]}),
        ),
        (state(&Value::Null), text("null")),
        (ask(is_it()), text("input")),
    ] {
        let service = yes();
        let response = decide(&service, &request).unwrap();
        assert_eq!(service.body(), body_of(json!([part])));
        assert_eq!(*response.answers[0].value(), YES);
    }
}

#[test]
fn get_decision_async_no_model_sends_request_without_model() {
    let body = json!({
        "model": "service-default",
        "answers": [{"type": "predicate", "name": "q", "probability": 1.0}],
    });
    let service = service(&body);
    let client = builder().transport(service.clone()).build().unwrap();
    let response = run(client.decide(&ask(is_it()), &DecisionOptions::new())).unwrap();
    let mut expected = body_of(json!([text("input")]));
    expected["model"] = Value::Null;
    assert_eq!(service.body(), expected);
    assert_eq!(response.model.as_deref(), Some("service-default"));
}

#[test]
fn get_decision_async_omitted_choice_and_score_instructions_sends_empty_text_part() {
    let service = service(&answers(json!([
        {
            "type": "choice",
            "name": "choice",
            "choice": "a",
            "probabilities": [{"value": "a", "probability": 1.0}],
        },
        {
            "type": "score",
            "name": "score",
            "score": 0,
            "probabilities": [{"value": 0, "label": "low", "probability": 1.0}],
        },
    ])));
    let request = questions([
        DecisionQuestion::choice("choice", [("a", "A"), ("b", "B")]),
        DecisionQuestion::score("score", [("low", "Low"), ("high", "High")]),
    ]);
    let response = decide(&service, &request.contents("hello")).unwrap();
    let expected = json!([
        {
            "type": "choice",
            "choices": [
                {"value": "a", "description": "A"},
                {"value": "b", "description": "B"},
            ],
            "instructions": [text("")],
            "name": "choice",
        },
        {
            "type": "score",
            "instructions": [text("")],
            "levels": [
                {"label": "low", "description": "Low"},
                {"label": "high", "description": "High"},
            ],
            "name": "score",
        },
    ]);
    assert_eq!(service.body()["questions"], expected);
    assert_eq!(response.answers.len(), 2);
}

#[test]
fn get_decision_async_unsupported_content_throws() {
    let service = yes();
    let sound = questions([is_it()]).contents(Content::data([1, 2, 3], "audio/wav"));
    let picture = image("https://example.com/a.png", "low");
    let candidates = [("a", picture), ("b", Content::text("B"))];
    let candidate = DecisionQuestion::choice("q", candidates).instructions("Which?");
    for request in [sound, ask(candidate)] {
        let error = decide(&service, &request).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported, "{error}");
    }
    assert!(service.requests().is_empty());
}

#[test]
fn get_decision_async_invalid_binary_answer_throws() {
    let choice = json!({
        "type": "choice",
        "name": "q",
        "choice": "a",
        "probabilities": [{"value": "a", "probability": 1.0}],
        "confidence": 1.0,
    });
    let too_much = json!({"type": "predicate", "name": "q", "probability": 1.5});
    for answer in [choice, too_much] {
        let error = read(is_it(), json!([answer])).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
}

#[test]
fn get_decision_async_non_candidate_choice_throws() {
    let answer = json!([{
        "type": "choice",
        "name": "q",
        "choice": true,
        "probabilities": [{"value": "a", "probability": 1.0}],
        "confidence": 1.0,
    }]);
    let error = read(which(), answer).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}

#[test]
fn get_decision_async_missing_answer_is_unanswered() {
    for body in [
        json!([]),
        json!([{"type": "predicate", "name": "other", "probability": 0.5}]),
        json!([{"type": "predicate", "probability": 0.5}]),
    ] {
        let answer = read(is_it(), body).unwrap();
        assert_eq!(answer.question_id(), "q");
        let expected = DecisionValue::Unanswered {
            kind: DecisionKind::Binary,
            reason: None,
        };
        assert_eq!(*answer.value(), expected);
    }
}

#[test]
fn get_decision_async_extra_and_duplicate_answers_last_asked_answer_wins() {
    let body = json!([
        {"type": "predicate", "name": "q", "probability": 0.25},
        {"type": "predicate", "name": "other", "probability": 0.5},
        {"type": "predicate", "name": "q", "probability": 0.75},
    ]);
    let expected = DecisionValue::Binary {
        true_probability: 0.75,
    };
    assert_eq!(*read(is_it(), body).unwrap().value(), expected);
}

#[test]
fn get_decision_async_choice_distribution_is_passed_through_as_reported() {
    let answer = json!([{
        "type": "choice",
        "name": "q",
        "choice": "c",
        "probabilities": [
            {"value": "b", "probability": 0.25},
            {"value": "c", "probability": 0.5},
            {"value": "b", "probability": 0.4},
        ],
        "confidence": 1.0,
    }]);
    let answer = read(which(), answer).unwrap();
    assert_eq!(answer.selected::<String>().unwrap(), "c");
    assert_eq!(pairs(answer.value()), [("b", 0.4), ("c", 0.5)]);
}

fn score(place: f64, probabilities: Value) -> Value {
    json!([{
        "type": "score",
        "name": "q",
        "score": place,
        "probabilities": probabilities,
        "confidence": 1.0,
    }])
}

#[test]
fn get_decision_async_score_distribution_is_passed_through_as_reported() {
    let probabilities = json!([
        {"value": 7, "label": "high", "probability": 0.0},
        {"value": 0, "label": "extreme", "probability": 0.0},
    ]);
    let answer = read(how_much(), score(0.0, probabilities)).unwrap();
    assert_eq!(pairs(answer.value()), [("high", 0.0), ("extreme", 0.0)]);
    let DecisionValue::Score { score, .. } = answer.value() else {
        panic!("{answer:?}");
    };
    assert_eq!(*score, Some(0.0));
}

#[test]
fn get_decision_async_score_is_clamped_to_level_scale() {
    let probabilities = json!([
        {"value": 0, "label": "low", "probability": 0.0},
        {"value": 1, "label": "high", "probability": 1.0},
    ]);
    let answer = read(how_much(), score(1.000_000_1, probabilities)).unwrap();
    let DecisionValue::Score { score, .. } = answer.value() else {
        panic!("{answer:?}");
    };
    assert_eq!(*score, Some(1.0));
}

#[test]
fn get_decision_async_service_error_propagates_client_result_exception() {
    for status in [429, 503, 400, 401] {
        let status = StatusCode::from_u16(status).unwrap();
        let service = Service::with(status, &json!({"error": {"message": "failure"}}));
        let request = ask(is_it());
        let error = run(client_of(&service).decide(&request, &DecisionOptions::new())).unwrap_err();
        let cause = error.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(cause.status, Some(status));
    }
}

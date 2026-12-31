//! The Decisions API: what no test of Microsoft has.

use agent_framework_core::decision::{
    DecisionAnswer, DecisionClient as _, DecisionOptions, DecisionQuestion, DecisionValue,
};
use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result, UsageDetails};
use agent_framework_openai::decisions::DecisionDialect;
use agent_framework_openai::response::ServiceError;
use http::StatusCode;
use serde_json::{Value, json};

use crate::decisions::{
    MODEL, answers, ask, body_of, builder, client_of, decide, how_much, image, is_it, pairs, read,
    service, which, yes,
};
use crate::requests::{Service, run};

fn input() -> Value {
    json!([{"type": "input_text", "text": "input"}])
}

#[test]
fn a_refusal_has_the_kind_of_a_client_without_a_chat() {
    for (status, kind) in [
        (400, ErrorKind::IntegrationInvalidRequest),
        (401, ErrorKind::IntegrationInvalidAuth),
        (429, ErrorKind::Integration),
        (503, ErrorKind::Integration),
    ] {
        let body = json!({"error": {"message": "no", "code": "a_code"}});
        let service = Service::with(StatusCode::from_u16(status).unwrap(), &body);
        let error = decide(&service, &ask(is_it())).unwrap_err();
        assert_eq!(error.kind(), kind, "{status}");
        let cause = error.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(cause.code.as_deref(), Some("a_code"));
        let text = "The service failed to answer the questions: ";
        assert!(error.message().starts_with(text), "{error}");
    }
}

/// Only options that the service knows go into the body. The others can be a mistake, or be about the call.
#[test]
fn options_go_to_their_place() {
    let service = yes();
    let options = DecisionOptions::new()
        .with("safety_identifier", "person-1")
        .with("prompt_cache_options", json!({"mode": "explicit"}))
        .with("prompt_cache_key", Value::Null)
        .with("unknown", true)
        .with("extra_headers", json!({"x-team": "claims"}))
        .with("extra_query", json!({"trace": true}))
        .with("timeout", 5);
    run(client_of(&service).decide(&ask(is_it()), &options)).unwrap();
    let mut expected = body_of(input());
    expected["safety_identifier"] = "person-1".into();
    expected["prompt_cache_options"] = json!({"mode": "explicit"});
    assert_eq!(service.body(), expected);
    let request = service.request();
    assert_eq!(request.path, "decisions?trace=true");
    assert_eq!(request.headers["x-team"], "claims");
    assert_eq!(request.headers["accept"], "application/json");
    assert_eq!(request.call.idle_timeout.unwrap().as_secs(), 5);
}

/// Another service has one more option and explains its errors.
struct Other;

impl DecisionDialect for Other {
    fn body(&self, options: &DecisionOptions, body: &mut JsonMap) -> Result<()> {
        if options.additional_properties.contains_key("impossible") {
            return Err(Error::new(ErrorKind::Unsupported, "not here"));
        }
        body.insert("region".into(), "eu".into());
        Ok(())
    }

    fn explain(&self, error: Error) -> Error {
        Error::new(error.kind(), format!("Other: {}", error.message()))
    }
}

#[test]
fn a_dialect_changes_the_body_and_the_errors() {
    let with = |service: &Service| {
        let builder = builder().model(MODEL).transport(service.clone());
        builder.dialect(Other).build().unwrap()
    };
    let request = ask(is_it());
    let good = yes();
    run(with(&good).decide(&request, &DecisionOptions::new())).unwrap();
    assert_eq!(good.body()["region"], "eu");
    let impossible = DecisionOptions::new().with("impossible", true);
    let error = run(with(&good).decide(&request, &impossible)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert_eq!(good.requests().len(), 1);
    let broken = service(&json!({}));
    let error = run(with(&broken).decide(&request, &DecisionOptions::new())).unwrap_err();
    assert!(error.message().starts_with("Other: "), "{error}");
}

/// Texts in several parts are one description. Other files than images have no place in a question.
#[test]
fn a_description_is_one_text_and_a_question_can_have_images() {
    let service = service(&answers(json!([])));
    let parts = [Content::text("Payments"), Content::text(" and invoices")];
    let question = DecisionQuestion::choice("q", [("a", parts)]);
    let question = question.instructions([image("https://x.test/a.png", "high")]);
    decide(&service, &ask(question)).unwrap();
    let sent = &service.body()["questions"][0];
    assert_eq!(sent["choices"][0]["description"], "Payments and invoices");
    let picture =
        json!({"type": "input_image", "image_url": "https://x.test/a.png", "detail": "high"});
    assert_eq!(sent["instructions"], json!([picture]));
    let pdf = Content::data(b"%PDF", "application/pdf");
    let question = DecisionQuestion::binary("q", pdf);
    let error = decide(&service, &ask(question)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.message().contains("application/pdf"), "{error}");
}

/// The order of the answers does not matter, and each question gets one.
#[test]
fn answers_have_the_order_of_the_questions() {
    let ids = ["c", "a", "b"];
    let body = answers(json!([
        {"type": "predicate", "name": "a", "probability": 0.1},
        {"type": "surprise", "name": "b", "probability": 0.2},
        {"type": "predicate", "name": "c", "probability": 0.3},
    ]));
    let questions = ids.map(|id| DecisionQuestion::binary(id, "Is it?"));
    let request = crate::decisions::questions(questions).contents("input");
    let response = decide(&service(&body), &request).unwrap();
    let found: Vec<_> = response
        .answers
        .iter()
        .map(DecisionAnswer::question_id)
        .collect();
    assert_eq!(found, ids);
    let is_open = |id| {
        let answer: &DecisionAnswer = response.answer(id).unwrap();
        matches!(
            answer.value(),
            DecisionValue::Unanswered { reason: None, .. }
        )
    };
    assert_eq!(ids.map(is_open), [false, false, true]);
}

fn assert_invalid(question: DecisionQuestion, answer: Value) {
    let shown = answer.to_string();
    let error = read(question, json!([answer])).unwrap_err();
    let kind = error.kind();
    assert_eq!(kind, ErrorKind::IntegrationInvalidResponse, "{shown}");
    assert!(error.message().contains("question 'q'"), "{error}");
}

/// A number that is not there is no zero: a program would act on it.
#[test]
fn an_answer_without_its_numbers_is_an_error() {
    let predicate = json!({"type": "predicate", "name": "q"});
    assert_invalid(is_it(), predicate.clone());
    for wrong in [json!("0.5"), json!(-0.1), json!([]), Value::Null] {
        let mut predicate = predicate.clone();
        predicate["probability"] = wrong;
        assert_invalid(is_it(), predicate);
    }
    assert_invalid(which(), json!({"type": "choice", "name": "q"}));
    let choice =
        |one: Value| json!({"type": "choice", "name": "q", "choice": "a", "probabilities": [one]});
    assert_invalid(which(), choice(json!({"value": false, "probability": 1})));
    assert_invalid(which(), choice(json!({"value": "a"})));
    assert_invalid(which(), choice(json!(1)));
    assert_invalid(how_much(), json!({"type": "score", "name": "q"}));
    assert_invalid(
        how_much(),
        json!({"type": "choice", "name": "q", "choice": "low"}),
    );
}

/// .NET gives a confidence of 0 when the service gives none.
#[test]
fn a_confidence_that_the_service_does_not_give_is_absent() {
    let answer = json!({"type": "choice", "name": "q", "choice": "a", "probabilities": []});
    let found = read(which(), json!([answer])).unwrap();
    assert_eq!(found.additional_properties, JsonMap::new());
    assert_eq!(pairs(found.value()), []);
}

#[test]
fn a_score_below_the_scale_is_the_first_level() {
    let answer = json!({"type": "score", "name": "q", "score": -0.000_001, "probabilities": []});
    let found = read(how_much(), json!([answer])).unwrap();
    let DecisionValue::Score { score, .. } = found.value() else {
        panic!("{found:?}");
    };
    assert_eq!(*score, Some(0.0));
}

#[test]
fn a_body_that_is_no_answer_is_an_error() {
    for text in [
        "",
        "[]",
        "<html>",
        "{\"answers\": 1}",
        "{\"answers\": [1e999]}",
    ] {
        let service = Service::with_text(StatusCode::OK, text.to_owned());
        let error = decide(&service, &ask(is_it())).unwrap_err();
        let kind = error.kind();
        assert_eq!(kind, ErrorKind::IntegrationInvalidResponse, "{text}");
    }
    let service = service(&json!({"error": {"message": "too many questions"}}));
    let error = decide(&service, &ask(is_it())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.message().contains("too many questions"), "{error}");
}

/// Odd parts beside the answers do not take them away.
#[test]
fn a_model_and_a_usage_of_another_form_do_not_matter() {
    let mut body = answers(json!([{"type": "predicate", "name": "q", "probability": 1}]));
    body["model"] = 5.into();
    body["usage"] = json!({"input_tokens": 7, "input_tokens_details": "none"});
    let response = decide(&service(&body), &ask(is_it())).unwrap();
    assert_eq!(response.model, None);
    let usage = response.usage.unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(7));
    assert_eq!(usage.get(UsageDetails::CACHE_READ), None);
}

/// Each doubled outcome is found at once, so an answer of a bad service does not hold the program.
#[test]
fn a_long_distribution_with_doubled_outcomes_is_quick() {
    let one = |number: usize| json!({"value": format!("c{}", number % 20_000), "probability": 0.5});
    let probabilities: Vec<_> = (0..40_000).map(one).collect();
    let answer =
        json!({"type": "choice", "name": "q", "choice": "c1", "probabilities": probabilities});
    let start = std::time::Instant::now();
    let found = read(which(), json!([answer])).unwrap();
    assert_eq!(pairs(found.value()).len(), 20_000);
    assert!(start.elapsed().as_secs() < 5);
}

#[test]
fn two_calls_at_the_same_time_do_not_mix() {
    let service = yes();
    let client = client_of(&service);
    let (first, second) = (ask(is_it()), ask(is_it()).contents("second"));
    let options = [
        DecisionOptions::new(),
        DecisionOptions::new().model("other"),
    ];
    let both = async {
        tokio::join!(
            client.decide(&first, &options[0]),
            client.decide(&second, &options[1])
        )
    };
    let (one, two) = run(both);
    assert_eq!(one.unwrap(), two.unwrap());
    let bodies = service.requests().into_iter();
    let bodies = bodies.map(|it| serde_json::from_slice::<Value>(&it.body).unwrap());
    let facts = bodies.map(|it| {
        (
            it["model"].clone(),
            it["input"][0]["content"][0]["text"].clone(),
        )
    });
    let expected = [(MODEL, "input"), ("other", "second")];
    let expected = expected.map(|(model, text)| (json!(model), json!(text)));
    assert_eq!(facts.collect::<Vec<_>>(), expected);
}

#[test]
fn debug_shows_no_key() {
    let client = builder().api_key("sk-very-secret").model(MODEL);
    let client = client.build().unwrap();
    let shown = format!("{client:?}");
    assert!(
        shown.contains(MODEL) && !shown.contains("very-secret"),
        "{shown}"
    );
}

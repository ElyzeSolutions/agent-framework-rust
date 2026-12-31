use agent_framework_clients::{DecisionDefinition, UnansweredQuestions};
use agent_framework_core::decision::{
    DecisionAnswer, DecisionKind, DecisionOptions, DecisionQuestion, DecisionRequest,
    DecisionResponse, DecisionValue, UnansweredReason,
};
use agent_framework_core::types::{Content, Error, ErrorKind};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::decisions::{Category, Service, answers, definition, levels, ticket};

#[tokio::test]
async fn get_decision_async_binds_typed_result_and_retains_response() {
    let definition = definition();
    let service = Service::of_ticket();
    let options = DecisionOptions::new().model("model");
    let state = ticket("I need a refund for a defective product.");
    let request = definition.request().state(state).unwrap();

    let decision = definition.decide(&service, &request, &options).await;
    let decision = decision.unwrap();

    let [(seen, seen_options)] = &service.seen()[..] else {
        panic!("one call")
    };
    assert_eq!(*seen_options, options);
    let state = json!({"message": "I need a refund for a defective product."});
    assert_eq!(seen.state, Some(state));
    assert_eq!(seen.contents, []);
    assert_eq!(seen.questions(), definition.questions());
    assert_eq!(decision.value.category, Category::Technical);
    assert_eq!(decision.value.refund_request_probability, 0.25);
    assert_eq!(decision.value.satisfaction, 1.6);
    assert_eq!(decision.response.model.as_deref(), Some("test-model"));
    assert_eq!(decision.response.answers.len(), 3);

    let answer = decision.response.answer("category").unwrap();
    let distribution: Vec<(Category, f64)> = answer.distribution().unwrap();
    let expected = [
        (Category::Billing, 0.2),
        (Category::Technical, 0.5),
        (Category::Account, 0.3),
    ];
    assert_eq!(distribution, expected);
    let score = decision.response.answer("satisfaction").unwrap();
    score.distribution::<Category>().unwrap_err();
    score.selected::<Category>().unwrap_err();
}

#[tokio::test]
async fn get_decision_async_json_state_overload_sends_state_and_optional_contents() {
    let definition = definition();
    let service = Service::of_ticket();
    let request = definition.request().state(json!({"message": "json state"}));
    let request = request.unwrap().contents("supporting text");
    let decision = definition
        .decide(&service, &request, &DecisionOptions::new())
        .await;
    assert_eq!(decision.unwrap().value.category, Category::Technical);
    let seen = service.request();
    assert_eq!(seen.state, Some(json!({"message": "json state"})));
    assert_eq!(seen.contents, [Content::text("supporting text")]);
}

#[tokio::test]
async fn get_decision_async_sends_json_null_state() {
    let definition = definition();
    let service = Service::of_ticket();
    let nothing: Option<String> = None;
    let request = definition.request().state(nothing).unwrap();
    let decision = definition
        .decide(&service, &request, &DecisionOptions::new())
        .await;
    decision.unwrap();
    assert_eq!(service.request().state, Some(Value::Null));
}

fn unanswered(question: &DecisionQuestion, reason: Option<UnansweredReason>) -> DecisionAnswer {
    DecisionAnswer::unanswered(&question.id, question.kind(), reason).unwrap()
}

async fn error_of(service: &Service) -> Error {
    let definition = definition();
    let request = definition.request().state("request").unwrap();
    let decision = definition
        .decide(service, &request, &DecisionOptions::new())
        .await;
    decision.unwrap_err()
}

#[tokio::test]
async fn get_decision_async_unanswered_bound_question_throws_and_exposes_response() {
    let service = Service::new(|request| {
        let mut response = answers(request, Some(1.6));
        let refusal = Some(UnansweredReason::refusal());
        response.answers[1] = unanswered(&request.questions()[1], refusal);
        Ok(response)
    });
    let error = error_of(&service).await;
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    let questions: &UnansweredQuestions = error.detail().unwrap();
    assert_eq!(questions.ids, ["refundRequestProbability"]);
    assert!(error.message().contains("'refundRequestProbability'"));
    assert!(!error.message().contains("'category'"));
    let response: &DecisionResponse = error.detail().unwrap();
    let expected = DecisionValue::Unanswered {
        kind: DecisionKind::Binary,
        reason: Some(UnansweredReason::refusal()),
    };
    assert_eq!(*response.answers[1].value(), expected);
    assert_eq!(response.answers[0].kind(), DecisionKind::Choice);
}

#[tokio::test]
async fn get_decision_async_multiple_unanswered_questions_are_all_named() {
    let service = Service::new(|request| {
        let questions = request.questions().iter();
        let answers = questions.map(|question| unanswered(question, None));
        Ok(DecisionResponse::new(answers.collect()))
    });
    let error = error_of(&service).await;
    let questions: &UnansweredQuestions = error.detail().unwrap();
    let expected = ["category", "refundRequestProbability", "satisfaction"];
    assert_eq!(questions.ids, expected);
}

/// The right response with one change.
fn changed(
    change: impl Fn(&DecisionRequest, &mut Vec<DecisionAnswer>) + Send + Sync + 'static,
) -> Service {
    Service::new(move |request| {
        let mut response = answers(request, Some(1.6));
        change(request, &mut response.answers);
        Ok(response)
    })
}

fn choice(selected: &str, probabilities: &[(&str, f64)]) -> DecisionAnswer {
    let probabilities = probabilities.iter().copied();
    DecisionAnswer::choice("category", selected, probabilities).unwrap()
}

#[tokio::test]
async fn get_decision_async_rejects_response_not_matching_sent_request() {
    let services = [
        changed(|_, answers| {
            let probabilities = [("Billing", 0.2), ("technical", 0.5), ("Account", 0.3)];
            answers[0] = choice("technical", &probabilities);
        }),
        changed(|_, answers| {
            let mut probabilities = vec![("Billing", 0.2), ("Technical", 0.5)];
            probabilities.extend([("Account", 0.2), ("Other", 0.1)]);
            answers[0] = choice("Technical", &probabilities);
        }),
        changed(|_, answers| {
            answers[0] = DecisionAnswer::binary("category", 0.5).unwrap();
        }),
        changed(|_, answers| {
            answers[1] = DecisionAnswer::binary("different-question", 0.25).unwrap();
        }),
        changed(|_, answers| {
            answers.remove(2);
        }),
        changed(|request, answers| {
            let id = &request.questions()[1].id;
            answers[1] = DecisionAnswer::unanswered(id, DecisionKind::Score, None).unwrap();
        }),
        changed(|request, answers| {
            let question = &request.questions()[2];
            let probabilities = levels(question, [0.1, 0.2, 0.7]);
            answers[2] = DecisionAnswer::score(&question.id, 3.0, probabilities).unwrap();
        }),
    ];
    for (number, service) in services.iter().enumerate() {
        let error = error_of(service).await;
        let kind = error.kind();
        assert_eq!(kind, ErrorKind::IntegrationInvalidResponse, "{number}");
        assert!(error.detail::<DecisionResponse>().is_some(), "{number}");
        assert_eq!(error.detail::<UnansweredQuestions>(), None, "{number}");
        assert_eq!(service.seen().len(), 1);
    }
}

#[tokio::test]
async fn get_decision_async_binds_partial_or_reordered_distributions() {
    let services = [
        changed(|_, answers| {
            answers[0] = choice("Technical", &[("Billing", 0.5), ("Technical", 0.5)]);
        }),
        changed(|_, answers| {
            let probabilities = [("Technical", 0.5), ("Billing", 0.2), ("Account", 0.3)];
            answers[0] = choice("Technical", &probabilities);
        }),
        changed(|request, answers| {
            let question = &request.questions()[2];
            let mut probabilities = levels(question, [0.1, 0.2, 0.7]);
            probabilities.reverse();
            answers[2] = DecisionAnswer::score(&question.id, 1.0, probabilities).unwrap();
        }),
    ];
    for (service, satisfaction) in services.iter().zip([1.6, 1.6, 1.0]) {
        let definition = definition();
        let decision = definition
            .decide(service, &definition.request(), &DecisionOptions::new())
            .await;
        let value = decision.unwrap().value;
        assert_eq!(value.category, Category::Technical);
        assert_eq!(value.satisfaction, satisfaction);
    }
}

/// Rust knows it before the first request, because the schema of the type says which fields must be there.
#[test]
fn get_decision_async_rejects_required_unmapped_properties() {
    #[derive(Deserialize, JsonSchema)]
    #[expect(dead_code, reason = "only its schema counts")]
    struct Unmapped {
        probability: f64,
        required: String,
    }
    let definition = DecisionDefinition::<Unmapped>::builder().binary("probability");
    let error = definition.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("'required'"));
}

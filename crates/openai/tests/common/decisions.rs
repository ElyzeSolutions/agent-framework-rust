//! Clients of the Decisions API without a service.

use agent_framework_core::decision::{
    DecisionAnswer, DecisionClient as _, DecisionOptions, DecisionQuestion, DecisionRequest,
    DecisionResponse, DecisionValue,
};
use agent_framework_core::types::{Content, Result};
use agent_framework_openai::client::Environment;
use agent_framework_openai::decisions::{OpenAiDecisionClient, OpenAiDecisionClientBuilder};
use http::StatusCode;
use serde_json::{Value, json};

use crate::requests::{Service, run};

pub const MODEL: &str = "gpt-6-luna";

/// A builder that sees no variable of this machine.
pub fn builder() -> OpenAiDecisionClientBuilder {
    OpenAiDecisionClient::builder().environment(Environment::empty())
}

/// A client of this service.
pub fn client_of(service: &Service) -> OpenAiDecisionClient {
    let builder = builder().model(MODEL).transport(service.clone());
    builder.build().unwrap()
}

/// A service that gives the same answer to each request.
pub fn service(answer: &Value) -> Service {
    Service::with(StatusCode::OK, answer)
}

/// A service that says yes to the question `q`.
pub fn yes() -> Service {
    service(&answers(
        json!([{"type": "predicate", "name": "q", "probability": 1.0}]),
    ))
}

pub fn answers(answers: Value) -> Value {
    json!({"model": MODEL, "answers": answers})
}

/// The question `q`.
pub fn is_it() -> DecisionQuestion {
    DecisionQuestion::binary("q", "Is it?")
}

/// Two outcomes for the question `q`.
pub fn which() -> DecisionQuestion {
    DecisionQuestion::choice("q", [("a", "A"), ("b", "B")]).instructions("Which?")
}

/// A scale with two levels for the question `q`.
pub fn how_much() -> DecisionQuestion {
    DecisionQuestion::score("q", [("low", "Low"), ("high", "High")]).instructions("How much?")
}

/// Only questions.
pub fn questions(questions: impl IntoIterator<Item = DecisionQuestion>) -> DecisionRequest {
    DecisionRequest::new(questions).unwrap()
}

/// One question about the text `input`.
pub fn ask(question: DecisionQuestion) -> DecisionRequest {
    questions([question]).contents("input")
}

pub fn decide(service: &Service, request: &DecisionRequest) -> Result<DecisionResponse> {
    run(client_of(service).decide(request, &DecisionOptions::new()))
}

/// The answers of the service to one question.
pub fn read(question: DecisionQuestion, body: Value) -> Result<DecisionAnswer> {
    let response = decide(&service(&answers(body)), &ask(question))?;
    let [answer] = <[_; 1]>::try_from(response.answers).unwrap();
    Ok(answer)
}

/// The body of a request for the question `q`.
pub fn body_of(parts: Value) -> Value {
    json!({
        "input": [{"type": "message", "role": "user", "content": parts}],
        "model": MODEL,
        "questions": [{
            "type": "predicate",
            "instructions": [{"type": "input_text", "text": "Is it?"}],
            "name": "q",
        }],
    })
}

/// The ids and the numbers of a distribution.
pub fn pairs(value: &DecisionValue) -> Vec<(&str, f64)> {
    let (DecisionValue::Choice { probabilities, .. } | DecisionValue::Score { probabilities, .. }) =
        value
    else {
        panic!("{value:?} has no distribution");
    };
    let probabilities = probabilities.iter();
    probabilities
        .map(|one| (one.id.as_str(), one.value))
        .collect()
}

/// An image at another place, with the detail that the model looks at.
pub fn image(uri: &str, detail: &str) -> Content {
    let mut image = Content::uri(uri, Some("image/png")).unwrap();
    let properties = &mut image.additional_properties;
    properties.insert("detail".into(), detail.into());
    image
}

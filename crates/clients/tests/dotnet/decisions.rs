//! A ticket with three questions, and a service that answers them.

use std::sync::Mutex;

use agent_framework_clients::DecisionDefinition;
use agent_framework_core::BoxFuture;
use agent_framework_core::decision::{
    DecisionAnswer, DecisionClient, DecisionForm, DecisionOptions, DecisionQuestion,
    DecisionRequest, DecisionResponse,
};
use agent_framework_core::types::Result;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Category {
    /// Payment, invoice, or charge concerns.
    Billing,
    /// Product defects, errors, outages, or troubleshooting.
    Technical,
    /// Sign-in, profile, or account-access concerns.
    Account,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    /// Classify the customer's main concern.
    pub category: Category,
    /// Is the customer requesting a refund or payment reversal?
    pub refund_request_probability: f64,
    /// Rate the customer's satisfaction.
    pub satisfaction: f64,
}

/// What the program knows.
#[derive(Serialize, Deserialize, JsonSchema)]
pub struct Ticket {
    pub message: String,
}

pub fn ticket(message: &str) -> Ticket {
    Ticket {
        message: message.to_owned(),
    }
}

pub const LEVELS: [(&str, &str); 3] = [("low", "Low"), ("medium", "Medium"), ("high", "High")];

pub fn definition() -> DecisionDefinition<Analysis> {
    let definition = DecisionDefinition::builder()
        .choice("category")
        .binary("refundRequestProbability")
        .score("satisfaction", LEVELS);
    definition.build().unwrap()
}

/// The same, but the satisfaction is the mean of the levels.
pub fn definition_with_mean() -> DecisionDefinition<Analysis> {
    let definition = DecisionDefinition::builder()
        .choice("category")
        .binary("refundRequestProbability")
        .expected_score("satisfaction", LEVELS);
    definition.build().unwrap()
}

/// The probabilities of the levels of the question.
pub fn levels(question: &DecisionQuestion, values: [f64; 3]) -> Vec<(String, f64)> {
    let DecisionForm::Score { levels } = &question.form else {
        panic!("{question:?}")
    };
    let ids = levels.iter().map(|level| level.id.clone());
    ids.zip(values).collect()
}

pub fn category(id: &str) -> DecisionAnswer {
    let probabilities = [("Billing", 0.2), ("Technical", 0.5), ("Account", 0.3)];
    DecisionAnswer::choice(id, "Technical", probabilities).unwrap()
}

/// The right answers to the questions of the ticket.
pub fn answers(request: &DecisionRequest, score: Option<f64>) -> DecisionResponse {
    let [first, second, third] = request.questions() else {
        panic!("{request:?}")
    };
    let probabilities = levels(third, [0.1, 0.2, 0.7]);
    let mut response = DecisionResponse::new(vec![
        category(&first.id),
        DecisionAnswer::binary(&second.id, 0.25).unwrap(),
        DecisionAnswer::score(&third.id, score, probabilities).unwrap(),
    ]);
    response.model = Some("test-model".to_owned());
    response
}

type Answer = dyn Fn(&DecisionRequest) -> Result<DecisionResponse> + Send + Sync;

/// Answers with a function of the test, and keeps what it got.
pub struct Service {
    answer: Box<Answer>,
    seen: Mutex<Vec<(DecisionRequest, DecisionOptions)>>,
}

impl Service {
    pub fn new(
        answer: impl Fn(&DecisionRequest) -> Result<DecisionResponse> + Send + Sync + 'static,
    ) -> Self {
        Self {
            answer: Box::new(answer),
            seen: Mutex::default(),
        }
    }

    /// Gives the right answers.
    pub fn of_ticket() -> Self {
        Self::new(|request| Ok(answers(request, Some(1.6))))
    }

    pub fn seen(&self) -> Vec<(DecisionRequest, DecisionOptions)> {
        self.seen.lock().unwrap().clone()
    }

    /// The only request.
    pub fn request(&self) -> DecisionRequest {
        let seen = self.seen();
        let [(request, _)] = seen.as_slice() else {
            panic!("{seen:?}")
        };
        request.clone()
    }
}

impl DecisionClient for Service {
    fn decide<'a>(
        &'a self,
        request: &'a DecisionRequest,
        options: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        let seen = (request.clone(), options.clone());
        self.seen.lock().unwrap().push(seen);
        Box::pin(std::future::ready((self.answer)(request)))
    }
}

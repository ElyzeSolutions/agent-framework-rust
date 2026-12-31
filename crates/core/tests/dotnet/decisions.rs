//! Questions, answers and a client for the tests of decisions.

use std::sync::Mutex;

use agent_framework_core::BoxFuture;
use agent_framework_core::decision::{
    DecisionAnswer, DecisionClient, DecisionKind, DecisionOptions, DecisionQuestion,
    DecisionRequest, DecisionResponse, UnansweredReason,
};
use agent_framework_core::types::{Content, Result};
use serde::Serialize;

pub(crate) const IMAGE: [u8; 4] = [0x89, 0x50, 0x4E, 0x47];

pub(crate) fn image() -> Content {
    Content::data(IMAGE, "image/png")
}

/// The state of a program.
#[derive(Serialize)]
pub(crate) struct Ticket {
    pub(crate) subject: &'static str,
    pub(crate) priority: u8,
}

pub(crate) const TICKET: Ticket = Ticket {
    subject: "Refund",
    priority: 3,
};

/// One question of each kind.
pub(crate) fn request() -> DecisionRequest {
    let support = vec![Content::text("Support"), image()];
    let teams = [("a", vec![Content::text("Billing")]), ("b", support)];
    let levels = [("low", "Low"), ("medium", "Medium"), ("high", "High")];
    let questions = [
        DecisionQuestion::either("binary", "Yes", "No").instructions("Is it urgent?"),
        DecisionQuestion::choice("choice", teams).instructions("Which team?"),
        DecisionQuestion::score("score", levels).instructions("How severe?"),
    ];
    let request = DecisionRequest::new(questions).unwrap();
    request.state(TICKET).unwrap()
}

/// Two answers, and one question without an answer.
pub(crate) fn mixed_response() -> DecisionResponse {
    let refusal = UnansweredReason::refusal();
    DecisionResponse::new(vec![
        DecisionAnswer::binary("binary", 0.75).unwrap(),
        DecisionAnswer::choice("choice", "b", [("a", 0.1), ("b", 0.9)]).unwrap(),
        DecisionAnswer::unanswered("score", DecisionKind::Score, refusal).unwrap(),
    ])
}

/// Keeps the last request and gives the mixed answer.
#[derive(Default)]
pub(crate) struct Recorder(pub(crate) Mutex<Option<(DecisionRequest, DecisionOptions)>>);

impl DecisionClient for Recorder {
    fn decide<'a>(
        &'a self,
        request: &'a DecisionRequest,
        options: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        *self.0.lock().unwrap() = Some((request.clone(), options.clone()));
        Box::pin(async { Ok(mixed_response()) })
    }
}

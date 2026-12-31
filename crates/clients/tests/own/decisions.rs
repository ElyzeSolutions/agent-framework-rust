//! A decision as a value: services that answer in an odd way, and calls beside each other.

use agent_framework_clients::{DecisionDefinition, DecisionLayers, UnansweredQuestions};
use agent_framework_core::BoxFuture;
use agent_framework_core::decision::{
    DecisionAnswer, DecisionClient, DecisionKind, DecisionOptions, DecisionRequest,
    DecisionResponse,
};
use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_testkit::in_time;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
enum Team {
    /// Payments.
    Billing,
    /// Defects.
    Technical,
}

#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
struct Triage {
    /// Which team can help?
    team: Team,
    /// Is it urgent?
    urgent: f64,
}

fn definition() -> DecisionDefinition<Triage> {
    let definition = DecisionDefinition::builder().choice("team");
    definition.binary("urgent").build().unwrap()
}

fn team(selected: &str, probabilities: &[(&str, f64)]) -> DecisionAnswer {
    DecisionAnswer::choice("team", selected, probabilities.iter().copied()).unwrap()
}

fn urgent(value: f64) -> DecisionAnswer {
    DecisionAnswer::binary("urgent", value).unwrap()
}

/// The order does not matter, the first answer to a question counts, and other answers are only in the response.
#[test]
fn odd_answers_do_not_change_the_value() {
    let response = DecisionResponse::new(vec![
        DecisionAnswer::binary("surprise", 0.1).unwrap(),
        urgent(0.75),
        team("Technical", &[]),
        urgent(0.25),
    ]);
    let decision = definition().bind(response).unwrap();
    let expected = Triage {
        team: Team::Technical,
        urgent: 0.75,
    };
    assert_eq!(decision.value, expected);
    assert_eq!(decision.response.answers.len(), 4);
}

/// The program can look at the whole response after each error.
#[test]
fn an_answer_that_fits_no_question_is_an_error_with_the_response() {
    let other_kind = DecisionAnswer::binary("team", 0.5).unwrap();
    for answers in [
        vec![],
        vec![urgent(0.5)],
        vec![urgent(0.5), other_kind],
        vec![urgent(0.5), team("Sales", &[])],
        vec![urgent(0.5), team("Billing", &[("Sales", 0.1)])],
    ] {
        let response = DecisionResponse::new(answers);
        let error = definition().bind(response.clone()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert_eq!(error.detail::<DecisionResponse>(), Some(&response));
        assert!(error.detail::<UnansweredQuestions>().is_none());
    }
    let open = DecisionAnswer::unanswered("team", DecisionKind::Choice, None).unwrap();
    let response = DecisionResponse::new(vec![urgent(0.5), open]);
    let error = definition().bind(response).unwrap_err();
    let ids = &error.detail::<UnansweredQuestions>().unwrap().ids;
    assert_eq!(*ids, ["team"]);
}

/// Answers with the number in the state.
struct Echo;

impl DecisionClient for Echo {
    fn decide<'a>(
        &'a self,
        request: &'a DecisionRequest,
        options: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        Box::pin(async move {
            tokio::task::yield_now().await;
            let state = request.state.as_ref().and_then(Value::as_f64);
            let answers = vec![team("Billing", &[]), urgent(state.unwrap())];
            let mut response = DecisionResponse::new(answers);
            response.model.clone_from(&options.model);
            Ok(response)
        })
    }
}

#[tokio::test]
async fn two_decisions_at_the_same_time_do_not_mix() {
    let client = Echo.layers().configure(|options| {
        let model = options.model.as_deref().unwrap_or("none");
        options.model = Some(format!("{model}-large"));
    });
    let client = client.build();
    let definition = definition();
    let ask = |number: f64, model: &str| {
        let request = definition.request().state(number).unwrap();
        let options = DecisionOptions::new().model(model);
        let (definition, client) = (&definition, &client);
        async move { definition.decide(client, &request, &options).await.unwrap() }
    };
    let both = async { tokio::join!(ask(0.25, "a"), ask(0.5, "b")) };
    let (one, two) = in_time(both).await;
    assert_eq!((one.value.urgent, two.value.urgent), (0.25, 0.5));
    assert_eq!(one.response.model.as_deref(), Some("a-large"));
    assert_eq!(two.response.model.as_deref(), Some("b-large"));
}

use agent_framework_core::decision::{
    DecisionClient, DecisionOptions, DecisionQuestion, DecisionRequest,
};
use serde::Serialize;
use serde_json::json;

use crate::decisions::{Recorder, TICKET, image, mixed_response, request};

#[tokio::test]
async fn get_decision_async_serializes_state_and_passes_contents() {
    let options = DecisionOptions::new().model("model");
    let client = Recorder::default();
    let questions = request().questions().to_vec();
    let request = DecisionRequest::new(questions).unwrap();
    let request = request.state(TICKET).unwrap().contents(image());

    let response = client.decide(&request, &options).await.unwrap();

    assert_eq!(response, mixed_response());
    let (seen, seen_options) = client.0.into_inner().unwrap().unwrap();
    assert_eq!(seen.state.unwrap()["subject"], "Refund");
    assert_eq!(seen.contents, [image()]);
    assert_eq!(seen_options, options);
}

/// The names of the fields come from the type, so there are no options of a serializer.
#[tokio::test]
async fn get_decision_async_default_options_serializes_state() {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Order {
        status: &'static str,
        days_late: u8,
    }
    let question = || DecisionQuestion::binary("binary", "Is it late?");

    let request = DecisionRequest::new([question()]).unwrap();
    let request = request.state("late order").unwrap().contents(image());
    assert_eq!(request.state, Some(json!("late order")));
    assert_eq!(request.contents, [image()]);
    assert_eq!(request.questions(), [question()]);

    let order = Order {
        status: "delivered",
        days_late: 6,
    };
    let request = DecisionRequest::new([question()]).unwrap();
    let request = request.state(order).unwrap();
    let expected = json!({"status": "delivered", "daysLate": 6});
    assert_eq!(request.state, Some(expected));
    assert_eq!(request.contents, []);
}

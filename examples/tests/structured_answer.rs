use agent_framework::core::ResponseFormat;
use agent_framework_testkit::{FakeClient, in_time, say};

use super::*;

#[tokio::test]
async fn the_answer_becomes_a_rust_value() {
    let model = FakeClient::new([say(r#"{"name": "Paris", "description": "The capital."}"#)]);
    let city = in_time(ask(Arc::new(model.clone()))).await.unwrap();
    let expected = City {
        name: "Paris".to_owned(),
        description: "The capital.".to_owned(),
    };
    assert_eq!(city, expected);
    let request = &model.requests()[0];
    assert_eq!(
        request.options.response_format,
        Some(ResponseFormat::of::<City>())
    );
}

#[tokio::test]
async fn a_text_without_the_form_is_an_error() {
    let model = FakeClient::new([say("Paris is nice.")]);
    assert!(in_time(ask(Arc::new(model))).await.is_err());
}

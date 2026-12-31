use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, answer, in_time, results, say};

use super::*;

#[tokio::test]
async fn the_file_gives_the_agent_and_the_program_gives_the_function() {
    let arguments = r#"{"location": "Amsterdam", "unit": "celsius"}"#;
    let call = Content::function_call("1", "GetWeather", arguments);
    let model = FakeClient::new([answer(vec![call]), say("It is 21 degrees.")]);
    let text = in_time(ask(Arc::new(model.clone()))).await.unwrap();
    assert_eq!(text, "It is 21 degrees.");

    let last = &model.requests()[1];
    assert_eq!(last.options.temperature, Some(0.9));
    let expected = [("1", "The weather in Amsterdam is 21 degrees celsius.")];
    assert_eq!(results(last.messages.visible()), expected);
}

use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, answer, in_time, results, say};

use super::*;

#[tokio::test]
async fn the_model_gets_the_result_of_the_tool() {
    let call = Content::function_call("1", "get_weather", r#"{"location": "Seattle"}"#);
    let model = FakeClient::new([answer(vec![call]), say("It is sunny.")]);
    let text = in_time(ask(Arc::new(model.clone()))).await.unwrap();
    assert_eq!(text, "It is sunny.");

    let last = &model.requests()[1];
    let expected = [("1", "The weather in Seattle is sunny.")];
    assert_eq!(results(last.messages.visible()), expected);
}

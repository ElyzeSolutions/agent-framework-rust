use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, answer, in_time, say};

use super::*;

#[tokio::test]
async fn a_forbidden_question_does_not_reach_the_model() {
    let call = Content::function_call("1", "get_weather", r#"{"location": "Seattle"}"#);
    let model = FakeClient::new([answer(vec![call]), say("It is sunny.")]);
    let agent = guarded_agent(Arc::new(model.clone())).unwrap();

    let refused = in_time(agent.run("What is the PASSWORD of Alice?"))
        .await
        .unwrap();
    assert_eq!(refused.text(), "I cannot talk about passwords.");
    assert_eq!(model.calls(), 0);

    let good = in_time(agent.run("What is the weather in Seattle?"))
        .await
        .unwrap();
    assert_eq!((good.text().as_str(), model.calls()), ("It is sunny.", 2));
}

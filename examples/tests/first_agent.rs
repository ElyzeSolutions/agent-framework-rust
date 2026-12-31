use agent_framework_testkit::{FakeClient, in_time, say};

use super::*;

#[tokio::test]
async fn the_model_gets_the_instructions_and_the_question() {
    let model = FakeClient::new([say("Paris.")]);
    let answer = in_time(ask(Arc::new(model.clone()))).await.unwrap();
    assert_eq!(answer, "Paris.");

    let request = &model.requests()[0];
    let instructions = format!("{:?}", request.options.instructions);
    assert!(instructions.contains("friendly"));
    assert_eq!(
        request.messages.visible().next().unwrap().text(),
        "What is the largest city in France?"
    );
}

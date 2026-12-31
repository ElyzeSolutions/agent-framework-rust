use agent_framework_core::types::Message;
use agent_framework_testkit::{FakeClient, in_time, say};

use super::*;

#[tokio::test]
async fn the_reviewer_sees_the_slogan() {
    let model = FakeClient::new([say("Ride the spark."), say("Short and clear.")]);
    let client: Arc<dyn ChatClient> = Arc::new(model.clone());
    let team = slogan_team(&client).unwrap();
    let result = in_time(team.run("A slogan, please.".to_owned()))
        .await
        .unwrap();

    let texts = |answers: Vec<AgentResponse>| -> Vec<_> {
        answers.iter().map(AgentResponse::text).collect()
    };
    assert_eq!(texts(result.intermediate_outputs()), ["Ride the spark."]);
    assert_eq!(texts(result.outputs()), ["Short and clear."]);
    let last = &model.requests()[1];
    let seen: Vec<_> = last.messages.visible().map(Message::text).collect();
    assert_eq!(seen, ["A slogan, please.", "Ride the spark."]);
}

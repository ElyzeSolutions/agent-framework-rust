use agent_framework_testkit::{FakeClient, in_time, say};

use super::*;

#[tokio::test]
async fn the_reviewer_gets_the_poem_of_the_writer() {
    let model = FakeClient::new([say("Paws on the keys"), say("Charming.")]);
    let client: Arc<dyn ChatClient> = Arc::new(model.clone());
    let workflow = poem_workflow(&client).unwrap();
    let result = in_time(workflow.run("a cat".to_owned())).await.unwrap();
    assert_eq!(
        result.outputs::<String>(),
        ["Poem:\nPaws on the keys\n\nReview: Charming."]
    );

    let asked = model.requests()[1]
        .messages
        .visible()
        .next()
        .unwrap()
        .text();
    assert_eq!(asked, "Review this poem: Paws on the keys");
}

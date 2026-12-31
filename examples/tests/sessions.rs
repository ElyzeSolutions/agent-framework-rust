use agent_framework_testkit::{FakeClient, in_time, say};

use super::*;

#[tokio::test]
async fn the_second_start_knows_the_conversation_of_the_first_one() {
    let folder = tempfile::tempdir().unwrap();
    let mut seen = Vec::new();
    for _ in 0..2 {
        // Each round is a new start of the program: a new client, a new agent and a new store.
        let model = FakeClient::new([say("Hello Alice."), say("You love hiking.")]);
        let answers = in_time(talk(Arc::new(model.clone()), folder.path()))
            .await
            .unwrap();
        assert_eq!(answers, ["Hello Alice.", "You love hiking."]);
        seen.extend(
            model
                .requests()
                .iter()
                .map(|request| request.messages.len()),
        );
    }
    assert_eq!(seen, [1, 3, 5, 7]);
}

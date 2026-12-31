use agent_framework_testkit::{FakeClient, in_time, say};

use super::*;

#[tokio::test]
async fn a_person_with_a_name_gets_a_poem() {
    let model = FakeClient::new([say("Ada writes the first loop.")]);
    let texts = in_time(greet(Arc::new(model.clone()), "Ada"))
        .await
        .unwrap();
    assert_eq!(texts, ["Hello, Ada!", "Ada writes the first loop."]);
    assert_eq!(model.calls(), 1);
}

#[tokio::test]
async fn without_a_name_no_model_is_asked() {
    let model = FakeClient::default();
    let texts = in_time(greet(Arc::new(model.clone()), "")).await.unwrap();
    assert_eq!(
        texts,
        ["Hello, World!", "Tell me your name, and you get a poem."]
    );
    assert_eq!(model.calls(), 0);
}

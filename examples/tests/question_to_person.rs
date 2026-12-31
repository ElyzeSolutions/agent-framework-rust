use agent_framework_testkit::{FakeClient, in_time, say};

use super::*;

/// Starts the program two times and gives the last text. The second start has a model without an answer for a draft.
async fn play(decision: &str) -> String {
    let folder = tempfile::tempdir().unwrap();
    let model = FakeClient::new([say("Fresh bread at midnight.")]);
    let question = publish(Arc::new(model), folder.path(), None);
    let question = in_time(question).await.unwrap();
    assert_eq!(
        question,
        "Publish this text? (yes or no)\nFresh bread at midnight."
    );

    let model = FakeClient::default();
    let decision = Some(decision.to_owned());
    let end = publish(Arc::new(model.clone()), folder.path(), decision);
    let end = in_time(end).await.unwrap();
    assert_eq!(model.calls(), 0);
    end
}

#[tokio::test]
async fn the_second_start_goes_on_with_the_answer() {
    assert_eq!(play("yes").await, "Published: Fresh bread at midnight.");
    assert_eq!(play("no").await, "Not published.");
}

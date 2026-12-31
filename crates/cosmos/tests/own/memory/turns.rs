//! A turn is stored one time.

use agent_framework_cosmos::MemoryClient;
use serde_json::json;

use super::{store, turn};
use crate::support::{Fake, Seen, Trouble};

#[tokio::test]
async fn a_turn_has_the_form_of_the_toolkit() {
    let fake = Fake::new();
    let store = store(&fake).await;
    store.add_turn(&turn("ann", "t1", "Hello")).await.unwrap();
    let mut document = fake.documents("memories_turns").remove(0);
    let fields = document.as_object_mut().unwrap();
    assert_eq!(fields.remove("id").unwrap().as_str().unwrap().len(), 36);
    let created = fields.remove("created_at").unwrap();
    assert!(created.as_str().unwrap().starts_with("20"));
    let rest = json!({
        "user_id": "ann", "thread_id": "t1", "role": "user", "type": "turn", "content": "Hello",
        "metadata": {}, "tags": [], "ttl": 2_592_000,
    });
    assert_eq!(document, rest);
    assert_eq!(fake.batches()[0].partition(), json!(["ann", "t1"]));
    // Nobody learns here, so nothing counts the turns.
    assert_eq!(fake.documents("counter").len(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_lost_answer_does_not_store_a_turn_twice() {
    for trouble in [Trouble::LostAnswer, Trouble::LostRequest] {
        let fake = Fake::new();
        let store = store(&fake).await;
        fake.trouble(Seen::is_batch, trouble);
        store.add_turn(&turn("ann", "t1", "Hello")).await.unwrap();
        assert_eq!(fake.documents("memories_turns").len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn a_service_that_stays_away_is_an_error() {
    let fake = Fake::new();
    let store = store(&fake).await;
    for _ in 0..2 {
        fake.trouble(Seen::is_batch, Trouble::LostRequest);
    }
    store
        .add_turn(&turn("ann", "t1", "Hello"))
        .await
        .unwrap_err();
}

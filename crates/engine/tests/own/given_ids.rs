//! A client that gives the ids of its calls itself.

use agent_framework_core::types::{Annotation, ChatResponse, Content};
use agent_framework_testkit::{FakeClient, Play, Reply, answer, options, say, update};

use super::gives;

fn call_with_id(id: Option<&str>) -> Content {
    let mut call = Content::function_call("c1", "work", "{}");
    call.as_function_call_mut().unwrap().id = id.map(str::to_owned);
    call
}

/// The client puts a note into its own answer that the updates do not have.
async fn played(id: Option<&str>) -> ChatResponse {
    let work = gives("work", "worked");
    let noted = Content::text("Wait").with_annotation(Annotation::citation());
    let updates = vec![update(vec![Content::text("Wait"), call_with_id(id)])];
    let whole = answer(vec![noted, call_with_id(id)]);
    let client = FakeClient::new([Reply::Both(updates, whole), say("done").into()]);
    let played = Play::new(&client, options(std::slice::from_ref(&work)))
        .stream()
        .await;
    assert_eq!(work.call_count(), 1);
    played.response().clone()
}

#[tokio::test]
async fn the_answer_of_the_client_stays_when_its_calls_have_ids() {
    let response = played(Some("own-1")).await;
    let contents = &response.messages[0].contents;
    assert!(contents[0].annotations.is_some());
    let result = response.messages[1].contents[0].as_function_result();
    assert_eq!(result.unwrap().id.as_deref(), Some("own-1"));
}

#[tokio::test]
async fn the_updates_make_the_answer_when_the_loop_gives_the_ids() {
    let response = played(None).await;
    let contents = &response.messages[0].contents;
    assert!(contents[0].annotations.is_none());
    let result = response.messages[1].contents[0].as_function_result();
    assert!(result.unwrap().id.is_some());
}

//! Answers without updates, with an error, and the parts that must agree.

use agent_framework_chatkit::stream_agent_response;
use agent_framework_chatkit::types::{ItemKind, ThreadStreamEvent};
use agent_framework_core::AgentStream;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorKind, Message, Result,
};
use agent_framework_testkit::{agent_update, in_time, text_updates};
use futures_util::{StreamExt as _, stream};

async fn events_of(answer: AgentStream) -> Vec<Result<ThreadStreamEvent>> {
    let events = stream_agent_response(answer, "thr_1", None);
    in_time(events.collect()).await
}

fn answer(updates: Vec<Result<AgentResponseUpdate>>) -> AgentStream {
    AgentStream::from_updates(stream::iter(updates), AgentResponse::from_updates)
}

fn kinds(events: &[Result<ThreadStreamEvent>]) -> Vec<&str> {
    let kinds = events.iter().map(|event| match event {
        Ok(event) => event.type_name(),
        Err(_) => "failed",
    });
    kinds.collect()
}

#[tokio::test]
async fn an_answer_in_one_body_is_shown() {
    let response = AgentResponse::new(vec![Message::assistant("All at once")]);
    let events = events_of(AgentStream::from_response(response)).await;
    let expected = [
        "thread.item.added",
        "thread.item.updated",
        "thread.item.done",
    ];
    assert_eq!(kinds(&events), expected);
    let Some(Ok(ThreadStreamEvent::ItemDone(done))) = events.last() else {
        panic!("not the end: {events:?}");
    };
    let ItemKind::AssistantMessage(message) = &done.item.kind else {
        panic!("not a message: {done:?}");
    };
    assert_eq!(message.content[0].text, "All at once");
}

#[tokio::test]
async fn an_answer_without_a_text_in_one_body_gives_nothing() {
    let events = events_of(AgentStream::from_response(AgentResponse::default())).await;
    assert_eq!(kinds(&events), Vec::<&str>::new());
}

#[tokio::test]
async fn an_error_is_the_last_item() {
    let updates = text_updates("m1", &["Hel"]).into_iter().map(Ok);
    let error = Err(Error::new(ErrorKind::ChatClient, "broken"));
    let events = events_of(answer(updates.chain([error]).collect())).await;
    let expected = ["thread.item.added", "thread.item.updated", "failed"];
    assert_eq!(kinds(&events), expected);
}

#[tokio::test]
async fn all_events_are_about_one_item() {
    let contents = vec![Content::text("a"), Content::text("b")];
    let events = events_of(answer(vec![Ok(agent_update(None, contents))])).await;
    let mut events = events.into_iter().map(Result::unwrap);
    let Some(ThreadStreamEvent::ItemAdded(added)) = events.next() else {
        panic!("no new item");
    };
    let id = added.item.id.strip_prefix("msg_").unwrap();
    assert_eq!(id.len(), 32);
    assert_eq!(added.item.thread_id, "thr_1");
    assert!(added.item.created_at.ends_with("+00:00"), "{added:?}");
    for text in ["a", "b"] {
        let Some(ThreadStreamEvent::ItemUpdated(updated)) = events.next() else {
            panic!("no text {text}");
        };
        assert_eq!(updated.item_id, added.item.id);
    }
    let Some(ThreadStreamEvent::ItemDone(done)) = events.next() else {
        panic!("no end");
    };
    assert_eq!(done.item.id, added.item.id);
    assert_eq!(done.item.created_at, added.item.created_at);
    assert_eq!(events.next(), None);
}

#[tokio::test]
async fn two_answers_have_two_ids() {
    let mut ids = Vec::new();
    for _ in 0..2 {
        let updates = text_updates("m1", &["a"]).into_iter().map(Ok);
        let events = events_of(answer(updates.collect())).await;
        let Ok(ThreadStreamEvent::ItemAdded(added)) = &events[0] else {
            panic!("no new item: {events:?}");
        };
        ids.push(added.item.id.clone());
    }
    assert_ne!(ids[0], ids[1]);
}

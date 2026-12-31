use super::*;

const ADDED: &str = "thread.item.added";
const UPDATED: &str = "thread.item.updated";
const DONE: &str = "thread.item.done";

#[tokio::test]
async fn test_stream_empty_response() {
    assert_eq!(events_of(Vec::new()).await, []);
}

#[tokio::test]
async fn test_stream_single_text_update() {
    let events = events_of(vec![said("Hello world")]).await;
    assert_eq!(kinds(&events), [ADDED, UPDATED, DONE]);
    assert_eq!(delta(&events[1]), "Hello world");
    let content = &message(&events[2]).content;
    assert_eq!(content.len(), 1);
    assert_eq!(content[0].text, "Hello world");
}

#[tokio::test]
async fn test_stream_multiple_text_updates() {
    let events = events_of(vec![said("Hello "), said("world!")]).await;
    assert_eq!(kinds(&events), [ADDED, UPDATED, UPDATED, DONE]);
    assert_eq!(delta(&events[1]), "Hello ");
    assert_eq!(delta(&events[2]), "world!");
    assert_eq!(message(&events[3]).content[0].text, "Hello world!");
}

#[tokio::test]
async fn test_stream_with_custom_id_generator() {
    let answer = AgentStream::from_updates(stream::iter([Ok(said("Test"))]), |updates| {
        AgentResponse::from_updates(updates)
    });
    let new_id = |kind: &str| format!("custom_{kind}_123");
    let events = stream_agent_response(answer, "test_thread", Some(&new_id));
    let events = in_time(events.collect::<Vec<_>>()).await;
    let Ok(ThreadStreamEvent::ItemAdded(event)) = &events[0] else {
        panic!("not a new item: {events:?}");
    };
    assert_eq!(event.item.id, "custom_msg_123");
}

#[tokio::test]
async fn test_stream_empty_content_updates() {
    let events = events_of(vec![update(Vec::new()), update(Vec::new())]).await;
    assert_eq!(kinds(&events), [ADDED, DONE]);
    assert_eq!(message(&events[1]).content, []);
}

#[tokio::test]
async fn test_stream_non_text_content() {
    let image = Content::uri("https://example.com/a.png", Some("image/png")).unwrap();
    let events = events_of(vec![update(vec![image])]).await;
    assert_eq!(kinds(&events), [ADDED, DONE]);
    assert_eq!(message(&events[1]).content, []);
}

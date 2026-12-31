use agent_framework_chatkit::stream_agent_response;
use agent_framework_chatkit::types::{
    AssistantMessageItem, ItemKind, ThreadItemUpdate, ThreadStreamEvent,
};
use agent_framework_core::AgentStream;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content};
use agent_framework_testkit::{agent_update, in_time};
use futures_util::{StreamExt as _, stream};

mod test_stream_agent_response;

fn update(contents: Vec<Content>) -> AgentResponseUpdate {
    agent_update(None, contents)
}

fn said(text: &str) -> AgentResponseUpdate {
    update(vec![Content::text(text)])
}

async fn events_of(updates: Vec<AgentResponseUpdate>) -> Vec<ThreadStreamEvent> {
    let updates = stream::iter(updates.into_iter().map(Ok));
    let answer = AgentStream::from_updates(updates, AgentResponse::from_updates);
    let events = stream_agent_response(answer, "test_thread", None);
    let events = in_time(events.collect::<Vec<_>>()).await;
    events.into_iter().map(Result::unwrap).collect()
}

fn kinds(events: &[ThreadStreamEvent]) -> Vec<&str> {
    events.iter().map(ThreadStreamEvent::type_name).collect()
}

fn delta(event: &ThreadStreamEvent) -> &str {
    let ThreadStreamEvent::ItemUpdated(event) = event else {
        panic!("not an update: {event:?}");
    };
    let ThreadItemUpdate::TextDelta(delta) = &event.update else {
        panic!("not a text: {event:?}");
    };
    &delta.delta
}

fn message(event: &ThreadStreamEvent) -> &AssistantMessageItem {
    let ThreadStreamEvent::ItemDone(event) = event else {
        panic!("not the end: {event:?}");
    };
    let ItemKind::AssistantMessage(message) = &event.item.kind else {
        panic!("not a message: {event:?}");
    };
    message
}

//! The friendly way to run an agent, and the notebook of a run.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Message};
use agent_framework_core::{
    Agent, AgentExt, AgentInfo, AgentStream, ChatOptions, Delivery, ResponseStream, RunRequest,
    Session, Turn,
};
use futures_util::StreamExt as _;
use serde_json::json;

/// Says what it got.
#[derive(Default)]
struct Parrot(AgentInfo);

impl Agent for Parrot {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        ResponseStream::generate(move |out| async move {
            let session = request.session.as_ref().map_or("", Session::id).to_owned();
            let input: Vec<_> = request.input.iter().map(Message::text).collect();
            let text = format!("{} in {session}, {:?}", input.join("+"), request.delivery);
            out.send(AgentResponseUpdate::text_part(text.clone())).await;
            Ok(AgentResponse::new(vec![Message::assistant(text)]))
        })
    }
}

#[tokio::test]
async fn await_gives_the_answer_and_stream_gives_the_parts() {
    let agent: Box<dyn Agent> = Box::new(Parrot::default());
    let session = Session::with_id("s");
    let answer = agent.run("Hello").session(&session).await.unwrap();
    assert_eq!(answer.text(), format!("Hello in s, {:?}", Delivery::Whole));
    let mut stream = agent
        .run(["One", "Two"])
        .options(ChatOptions::default())
        .stream();
    let first = stream.next().await.unwrap().unwrap();
    assert_eq!(
        first.text(),
        format!("One+Two in , {:?}", Delivery::Streamed)
    );
}

#[test]
fn messages_of_a_provider_say_where_they_come_from() {
    let mut turn = Turn::default();
    turn.add_messages("memory", [Message::user("a")]);
    turn.add_messages_of("memory", &["old".to_owned()], [Message::user("b")]);
    let known = Message::user("c").with_property(
        "_attribution",
        json!({"source_id": "first", "origin_session_ids": ["x"]}),
    );
    turn.add_messages_of("search", &["x".to_owned(), "y".to_owned()], [known]);
    let messages = turn.context().iter().flat_map(|(_, messages)| messages);
    let marks: Vec<_> = messages
        .map(|message| message.additional_properties["_attribution"].clone())
        .collect();
    assert_eq!(
        marks,
        [
            json!({"source_id": "memory"}),
            json!({"source_id": "memory", "origin_session_ids": ["old"]}),
            json!({"source_id": "first", "origin_session_ids": ["x", "y"]}),
        ]
    );
    assert_eq!(turn.context().len(), 2, "one list for each provider");
}

#[test]
fn compaction_can_put_a_message_between_two_of_one_provider() {
    let mut turn = Turn::default();
    turn.add_messages("history", [Message::user("a"), Message::user("b")]);
    let taken = turn.take_context();
    assert_eq!(turn.context(), []);
    let [(id, messages)] = taken.try_into().unwrap();
    let [a, b] = messages.try_into().unwrap();
    let note = ("compaction".into(), vec![Message::user("note")]);
    turn.set_context(vec![(Arc::clone(&id), vec![a]), note, (id, vec![b])]);
    turn.add_messages("history", [Message::user("c")]);
    turn.add_messages("compaction", [Message::user("d")]);
    let texts = |(id, list): &(Arc<str>, Vec<Message>)| {
        let texts: Vec<_> = list.iter().map(Message::text).collect();
        format!("{id}: {}", texts.join(" "))
    };
    assert_eq!(
        turn.context().iter().map(texts).collect::<Vec<_>>(),
        [
            "history: a",
            "compaction: note",
            "history: b c",
            "compaction: d"
        ]
    );
}

mod filters;

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::transcript::Origin;
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt as _, HistoryStore as _, Session};
use agent_framework_testkit::{FakeClient, Reply, answer, reloaded, saved_history, say};
use serde_json::json;

use crate::support::{Probe, Seen, broken, entries, last, play, texts};

#[tokio::test]
async fn invoking_async_returns_all_messages_async() {
    let client = FakeClient::new([say("one"), say("two")]);
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let session = Session::new();
    for text in ["first", "second"] {
        play(agent.run(text).session(&session), false)
            .await
            .unwrap();
    }
    let request = last(&client);
    let seen: Vec<_> = entries(&request)
        .iter()
        .map(|entry| (entry.message.text(), entry.origin.clone()))
        .collect();
    let old = Origin::History("in_memory".into());
    let expected = [
        ("first", old.clone()),
        ("one", old),
        ("second", Origin::Input),
    ];
    let expected = expected.map(|(text, origin)| (text.to_owned(), origin));
    assert_eq!(seen, expected);
}

#[tokio::test]
async fn invoked_async_custom_filter_overrides_default_async() {
    let facts = Probe::new("facts", &Seen::default(), |turn| {
        turn.add_messages("facts", [Message::user("fact")]);
    });
    let agent = ChatAgent::builder(FakeClient::new([say("answer")])).provider(facts);
    let (agent, session) = (agent.build().unwrap(), Session::new());
    play(agent.run("new").session(&session), false)
        .await
        .unwrap();
    assert_eq!(texts(&saved_history(&session)), ["new", "answer"]);
}

#[tokio::test]
async fn invoked_async_with_exception_does_not_add_messages_async() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([Reply::from(say("answer")), broken().into()]);
        let agent = ChatAgent::builder(client).build().unwrap();
        let session = Session::new();
        play(agent.run("good").session(&session), is_streamed)
            .await
            .unwrap();
        let run = agent.run("bad").session(&session);
        play(run, is_streamed).await.unwrap_err();
        assert_eq!(texts(&saved_history(&session)), ["good", "answer"]);
    }
}

#[tokio::test]
async fn invoked_async_with_empty_does_not_fail_async() {
    let mut empty = answer(Vec::new());
    empty.messages.clear();
    let agent = ChatAgent::builder(FakeClient::new([empty]))
        .build()
        .unwrap();
    let session = Session::new();
    let run = agent.run(Vec::<Message>::new()).session(&session);
    play(run, false).await.unwrap();
    assert_eq!(saved_history(&session), []);
}

#[tokio::test]
async fn state_keys_returns_default_key_when_no_options_provided() {
    let agent = ChatAgent::builder(FakeClient::default()).build().unwrap();
    let session = Session::new();
    play(agent.run("Hi").session(&session), false)
        .await
        .unwrap();
    let state = json!(session)["state"].clone();
    assert_eq!(state["in_memory"]["messages"].as_array().unwrap().len(), 2);
    // A session that Python saved.
    let saved = json!({
        "type": "session",
        "session_id": "s",
        "state": {"in_memory": {"messages": [
            {"type": "message", "role": "user", "contents": [{"type": "text", "text": "from Python"}]},
        ]}},
    });
    let session: Session = serde_json::from_value(saved).unwrap();
    assert_eq!(texts(&saved_history(&reloaded(&session))), ["from Python"]);
}

#[tokio::test]
async fn get_messages_returns_empty_list_when_null_session() {
    let messages = SessionHistory::new().load(&Session::new()).await;
    assert_eq!(messages.unwrap(), []);
}

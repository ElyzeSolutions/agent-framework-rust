//! A program chooses which messages a provider sees.

use agent_framework_agent::{ChatAgent, FilteredProvider, SessionHistory};
use agent_framework_core::types::{ChatResponse, Content, Message, Role};
use agent_framework_core::{AgentExt as _, History, Session};
use agent_framework_testkit::{FakeClient, in_time, say};

use crate::noted::{Noted, Notes, Seen, everything, stored, texts};

fn of_role(messages: &[Message], role: &Role) -> Vec<Message> {
    let messages = messages.iter().filter(|one| one.role == *role);
    messages.cloned().collect()
}

fn with_text(messages: &[Message], text: &str) -> Vec<Message> {
    let messages = messages.iter().filter(|one| one.text() == text);
    messages.cloned().collect()
}

/// What the provider saw in a run. The model must see all of the input, whatever the filters do.
async fn seen(
    filter: impl FnOnce(FilteredProvider) -> FilteredProvider,
    input: Vec<Message>,
    answer: Vec<Message>,
) -> Seen {
    let notes = Notes::default();
    let provider = filter(FilteredProvider::new(Noted(notes.clone())).unwrap());
    let client = FakeClient::new([ChatResponse::new(answer.clone())]);
    let agent = ChatAgent::builder(client.clone()).provider(provider);
    let agent = agent.build().unwrap();
    let response = in_time(agent.run(input.clone())).await.unwrap();
    assert_eq!(texts(&response.messages), texts(&answer));
    assert_eq!(
        texts(client.requests()[0].messages.visible()),
        texts(&input)
    );
    notes.seen()
}

fn questions(user: &str, system: &str) -> Vec<Message> {
    vec![Message::user(user), Message::system(system)]
}

#[tokio::test]
async fn invoking_core_async_uses_custom_provide_input_filter_async() {
    let notes = Notes::default();
    let provider = FilteredProvider::new(Noted(notes.clone())).unwrap();
    let client = FakeClient::new([say("one"), say("two")]);
    let agent = ChatAgent::builder(client)
        .provider(History::new(SessionHistory::new()))
        .provider(provider.input(everything));
    let agent = agent.build().unwrap();
    let session = Session::new();
    in_time(agent.run("History").session(&session))
        .await
        .unwrap();
    in_time(agent.run("External").session(&session))
        .await
        .unwrap();
    let seen = notes.seen();
    assert_eq!(seen.before, ["History", "one", "External"]);
    // The filter is for this provider only: after the run it sees the input again, and the history has each message once.
    assert_eq!(seen.input, ["External"]);
    let expected = ["History", "one", "External", "two"];
    assert_eq!(stored(&session).await, expected);
}

#[tokio::test]
async fn invoked_core_async_uses_custom_store_input_filter_async() {
    let answer = vec![
        Message::assistant("Response"),
        Message::tool(vec![Content::text("Tool response")]),
    ];
    let filter = |provider: FilteredProvider| {
        provider
            .saved_input(|turn| of_role(&turn.input, &Role::SYSTEM))
            .saved_answer(|turn| of_role(&turn.answer.messages, &Role::ASSISTANT))
    };
    let seen = seen(filter, questions("User msg", "System msg"), answer).await;
    assert_eq!(seen.before, ["User msg", "System msg"]);
    assert_eq!(seen.input, ["System msg"]);
    assert_eq!(seen.answer, ["Response"]);
}

#[tokio::test]
async fn invoked_core_async_uses_custom_response_filter_async() {
    let answer = vec![Message::assistant("Keep"), Message::assistant("Drop")];
    let filter = |provider: FilteredProvider| {
        provider.saved_answer(|turn| with_text(&turn.answer.messages, "Keep"))
    };
    let seen = seen(filter, vec![Message::user("Request")], answer).await;
    assert_eq!(seen.input, ["Request"]);
    assert_eq!(seen.answer, ["Keep"]);
}

#[tokio::test]
async fn invoked_core_async_request_and_response_filters_operate_independently_async() {
    let answer = vec![Message::assistant("Resp1"), Message::assistant("Resp2")];
    let filter = |provider: FilteredProvider| {
        provider
            .saved_input(|turn| of_role(&turn.input, &Role::SYSTEM))
            .saved_answer(|turn| with_text(&turn.answer.messages, "Resp1"))
    };
    let seen = seen(filter, questions("User", "System"), answer).await;
    assert_eq!(seen.input, ["System"]);
    assert_eq!(seen.answer, ["Resp1"]);
}

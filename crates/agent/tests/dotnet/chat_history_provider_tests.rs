mod filters;

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::transcript::Origin;
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt as _, History};
use agent_framework_testkit::{FakeClient, Reply, say};

use crate::support::{Seen, Shelf, broken, entries, last, play};

fn with_history(client: &FakeClient, seen: &Seen) -> ChatAgentBuilder {
    let shelf = Shelf {
        id: "shelf",
        old: vec![
            Message::user("old question"),
            Message::assistant("old answer"),
        ],
        seen: seen.clone(),
    };
    ChatAgent::builder(client.clone()).provider(History::new(shelf))
}

#[tokio::test]
async fn invoking_core_async_stamps_history_messages_with_chat_history_source_async() {
    let client = FakeClient::default();
    let agent = with_history(&client, &Seen::default()).build().unwrap();
    play(agent.run("new"), false).await.unwrap();
    let request = last(&client);
    let origins: Vec<_> = entries(&request).iter().map(|it| &it.origin).collect();
    let old = Origin::History("shelf".into());
    assert_eq!(origins, [&old, &old, &Origin::Input]);
}

#[tokio::test]
async fn invoked_core_async_calls_store_chat_history_with_filtered_messages_async() {
    for is_streamed in [false, true] {
        let (seen, client) = (Seen::default(), FakeClient::new([say("answer")]));
        let agent = with_history(&client, &seen).build().unwrap();
        play(agent.run("new"), is_streamed).await.unwrap();
        assert_eq!(seen.take(), ["load", "save new|answer"]);
    }
}

#[tokio::test]
async fn invoked_core_async_skips_storage_when_invoke_exception_is_not_null_async() {
    for is_streamed in [false, true] {
        let seen = Seen::default();
        let client = FakeClient::new([Reply::from(broken())]);
        let agent = with_history(&client, &seen).build().unwrap();
        play(agent.run("new"), is_streamed).await.unwrap_err();
        assert_eq!(seen.take(), ["load"]);
    }
}

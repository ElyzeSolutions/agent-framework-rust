mod filters;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt as _, History, Instructions, Session, Tool};
use agent_framework_testkit::{FakeClient, Reply, saved_history, say, tool};

use crate::support::{Probe, Seen, Shelf, broken, last, play, sent};

fn named(name: &str) -> Tool {
    tool(name, &[], |_| "ok".to_owned())
}

/// Runs with a history, a provider that adds a message, and a provider that looks.
async fn look() -> (Vec<String>, FakeClient) {
    let (seen, client) = (Seen::default(), FakeClient::new([say("answer")]));
    let shelf = Shelf {
        id: "shelf",
        old: vec![Message::user("old")],
        seen: Seen::default(),
    };
    let agent = ChatAgent::builder(client.clone())
        .provider(History::new(shelf))
        .provider(Probe::new("facts", &Seen::default(), |turn| {
            turn.add_messages("facts", [Message::user("fact")]);
        }))
        .provider(Probe::quiet("memory", &seen));
    let agent = agent.build().unwrap();
    play(agent.run("new"), false).await.unwrap();
    (seen.take(), client)
}

#[tokio::test]
async fn invoking_core_async_filters_input_to_external_only_by_default_async() {
    let (seen, client) = look().await;
    assert_eq!(seen[0], "memory before new");
    assert_eq!(sent(&client), ["old", "fact", "new"]);
}

#[tokio::test]
async fn invoked_core_async_calls_store_ai_context_with_filtered_messages_async() {
    let (seen, _) = look().await;
    assert_eq!(seen[1..], ["memory after new -> answer"]);
}

#[tokio::test]
async fn invoked_core_async_default_filter_excludes_non_external_messages_async() {
    let (seen, _) = look().await;
    assert!(!seen.join(" ").contains("fact"));
}

/// The providers hear of the failure, last one first. They get nothing to store.
#[tokio::test]
async fn invoked_core_async_skips_storage_when_invoke_exception_is_not_null_async() {
    for is_streamed in [false, true] {
        let seen = Seen::default();
        let client = FakeClient::new([Reply::from(broken())]);
        let agent = ChatAgent::builder(client)
            .provider(Probe::quiet("one", &seen))
            .provider(Probe::quiet("two", &seen));
        let (agent, session) = (agent.build().unwrap(), Session::new());
        let run = agent.run("new").session(&session);
        play(run, is_streamed).await.unwrap_err();
        let seen = seen.take();
        assert_eq!(seen[..2], ["one before new", "two before new"]);
        let failed = "failed new: The service is down.";
        let expected = [format!("two {failed}"), format!("one {failed}")];
        assert_eq!(seen[2..], expected);
        assert_eq!(saved_history(&session), []);
    }
}

#[tokio::test]
async fn invoking_core_async_merges_instructions_async() {
    let client = FakeClient::default();
    let more = Probe::new("more", &Seen::default(), |turn| {
        turn.add_instructions("Be short.");
    });
    let agent = ChatAgent::builder(client.clone()).instructions("Be kind.");
    let agent = agent.provider(more).build().unwrap();
    play(agent.run("Hi"), false).await.unwrap();
    let joined = Instructions::Text("Be kind.\nBe short.".to_owned());
    assert_eq!(last(&client).options.instructions, Some(joined));
}

#[tokio::test]
async fn invoking_core_async_merges_tools_async() {
    let client = FakeClient::default();
    let more = Probe::new("more", &Seen::default(), |turn| turn.add_tool(named("new")));
    let agent = ChatAgent::builder(client.clone()).tools(named("own"));
    let agent = agent.provider(more).build().unwrap();
    play(agent.run("Hi"), false).await.unwrap();
    let tools = last(&client).options.tools;
    let names: Vec<_> = tools.iter().map(Tool::name).collect();
    assert_eq!(names, ["own", "new"]);
}

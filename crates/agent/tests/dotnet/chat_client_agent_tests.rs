mod failed_runs;
mod history_of_a_run;

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::types::{
    AgentResponseUpdate, ChatResponseUpdate, Content, Message, Role,
};
use agent_framework_core::{AgentExt as _, History, Instructions, Session, Tool};
use agent_framework_testkit::{FakeClient, Reply, in_time, saved_history, say, tool, update};
use futures_util::StreamExt as _;

use crate::support::{Probe, Seen, last, play, sent, texts};

fn named(name: &str) -> Tool {
    tool(name, &[], |_| "ok".to_owned())
}

fn is_refused(first: &'static str, second: &'static str) {
    let seen = Seen::default();
    let agent = ChatAgent::builder(FakeClient::default())
        .provider(Probe::quiet(first, &seen))
        .provider(Probe::quiet(second, &seen));
    assert!(agent.build().is_err());
}

#[test]
fn constructor_throws_when_duplicate_ai_context_provider_state_keys() {
    is_refused("same", "same");
}

#[test]
fn constructor_throws_when_chat_history_provider_state_key_clashes_with_ai_context_provider() {
    for is_history_first in [false, true] {
        let history = History::new(SessionHistory::with_id("same"));
        let provider = Probe::quiet("same", &Seen::default());
        let agent = ChatAgent::builder(FakeClient::default());
        let agent = if is_history_first {
            agent.provider(history).provider(provider)
        } else {
            agent.provider(provider).provider(history)
        };
        assert!(agent.build().is_err());
    }
}

#[tokio::test]
async fn constructor_throws_when_ai_context_provider_state_key_clashes_with_default_in_memory_chat_history_provider()
 {
    let client = FakeClient::default();
    let agent = ChatAgent::builder(client.clone());
    let agent = agent.provider(Probe::quiet("in_memory", &Seen::default()));
    // It is no error before the agent needs its own history.
    let end = match agent.build() {
        Ok(agent) => {
            let session = Session::new();
            play(agent.run("Hi").session(&session), false).await.err()
        }
        Err(error) => Some(error),
    };
    assert!(end.is_some());
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn run_async_includes_base_instructions_in_options_async() {
    let client = FakeClient::default();
    let agent = ChatAgent::builder(client.clone()).instructions("base instructions");
    play(agent.build().unwrap().run("test"), false)
        .await
        .unwrap();
    let request = last(&client);
    let expected = Instructions::Text("base instructions".to_owned());
    assert_eq!(request.options.instructions, Some(expected));
    assert_eq!(sent(&client), ["test"]);
    assert_eq!(request.messages.visible().next().unwrap().role, Role::USER);
}

#[tokio::test]
async fn run_async_sets_author_name_on_all_response_messages_async() {
    for (name, author) in [(Some("TestAgent"), "TestAgent"), (None, "UnnamedAgent")] {
        let mut two = say("one");
        two.messages.push(Message::assistant("two"));
        let agent = ChatAgent::builder(FakeClient::new([two]));
        let agent = match name {
            Some(name) => agent.name(name),
            None => agent,
        };
        let answer = play(agent.build().unwrap().run("test"), false)
            .await
            .unwrap();
        let authors: Vec<_> = answer
            .messages
            .iter()
            .map(|message| message.author_name.as_deref())
            .collect();
        assert_eq!(authors, [Some(author), Some(author)]);
    }
}

#[tokio::test]
async fn run_async_works_with_empty_messages_when_no_messages_provided_async() {
    let client = FakeClient::new([say("Hi")]);
    let agent = ChatAgent::builder(client.clone()).instructions("base instructions");
    let agent = agent.build().unwrap();
    play(agent.run(Vec::<Message>::new()), false).await.unwrap();
    assert_eq!(sent(&client), [""; 0]);
    let expected = Instructions::Text("base instructions".to_owned());
    assert_eq!(last(&client).options.instructions, Some(expected));
}

async fn run_with_two_providers(is_streamed: bool) {
    let (seen, client) = (Seen::default(), FakeClient::new([say("response")]));
    let first = Probe::new("one", &seen, |turn| {
        turn.add_messages("one", [Message::system("provider1 context")]);
        turn.add_instructions("provider1 instructions");
        turn.add_tool(named("provider1_function"));
    });
    let copy = seen.clone();
    let second = Probe::new("two", &seen, move |turn| {
        let context = turn.context().iter();
        let known = texts(context.flat_map(|(_, messages)| messages));
        copy.add(format!("two sees {known:?} {:?}", turn.instructions));
        turn.add_messages("two", [Message::system("provider2 context")]);
        turn.add_instructions("provider2 instructions");
        turn.add_tool(named("provider2_function"));
    });
    let agent = ChatAgent::builder(client.clone())
        .instructions("base instructions")
        .tools(named("base_function"))
        .provider(first)
        .provider(second);
    let agent = agent.build().unwrap();
    play(agent.run("user message"), is_streamed).await.unwrap();

    let texts = ["provider1 context", "provider2 context", "user message"];
    assert_eq!(sent(&client), texts);
    let options = last(&client).options;
    let instructions = "base instructions\nprovider1 instructions\nprovider2 instructions";
    let instructions = Instructions::Text(instructions.to_owned());
    assert_eq!(options.instructions, Some(instructions));
    let tools: Vec<_> = options.tools.iter().map(Tool::name).collect();
    let expected = ["base_function", "provider1_function", "provider2_function"];
    assert_eq!(tools, expected);

    let mut lines = seen.take();
    let look = lines.remove(2);
    assert!(look.contains("provider1 context") && look.contains("provider1 instructions"));
    let expected = [
        "one before user message",
        "two before user message",
        "two after user message -> response",
        "one after user message -> response",
    ];
    assert_eq!(lines, expected);
}

#[tokio::test]
async fn run_async_invokes_multiple_ai_context_providers_in_order_async() {
    run_with_two_providers(false).await;
}

#[tokio::test]
async fn run_streaming_async_invokes_multiple_ai_context_providers_async() {
    run_with_two_providers(true).await;
}

#[tokio::test]
async fn run_async_invokes_ai_context_provider_and_succeeds_with_empty_ai_context_async() {
    let client = FakeClient::default();
    let base = named("base_function");
    let agent = ChatAgent::builder(client.clone())
        .instructions("base instructions")
        .tools(&base)
        .provider(Probe::quiet("empty", &Seen::default()));
    play(agent.build().unwrap().run("user message"), false)
        .await
        .unwrap();
    assert_eq!(sent(&client), ["user message"]);
    let options = last(&client).options;
    let instructions = Instructions::Text("base instructions".to_owned());
    assert_eq!(options.instructions, Some(instructions));
    assert!(options.tools.len() == 1 && options.tools[0].is_same(&base));
}

/// The updates of an agent whose model gives these updates.
async fn updates(parts: Vec<ChatResponseUpdate>) -> Vec<AgentResponseUpdate> {
    let client = FakeClient::new([Reply::Updates(parts)]);
    let agent = ChatAgent::builder(client).build().unwrap();
    let mut stream = agent.run("test").stream();
    let mut updates = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        updates.push(update.unwrap());
    }
    updates
}

fn part(text: &str, id: Option<&str>) -> ChatResponseUpdate {
    let mut part = update(vec![Content::text(text)]);
    part.message_id = id.map(str::to_owned);
    part
}

#[tokio::test]
async fn verify_chat_client_agent_streaming_async() {
    let updates = updates(vec![part("wh", None), part("at?", None)]).await;
    let texts: Vec<String> = updates.iter().map(AgentResponseUpdate::text).collect();
    let texts: Vec<&str> = texts
        .iter()
        .map(String::as_str)
        .filter(|text| !text.is_empty())
        .collect();
    assert_eq!(texts, ["wh", "at?"]);
}

#[tokio::test]
async fn run_streaming_async_with_null_message_id_passes_through_null_async() {
    let updates = updates(vec![part("Hello", None), part(" there", None)]).await;
    assert!(updates.iter().all(|update| update.message_id.is_none()));
}

#[tokio::test]
async fn run_streaming_async_with_provider_message_id_preserves_it_async() {
    let updates = updates(vec![part("Hello", Some("m1")), part("Bye", Some("m2"))]).await;
    let ids = updates
        .iter()
        .filter(|update| !update.contents.is_empty())
        .map(|update| update.message_id.as_deref());
    assert_eq!(ids.collect::<Vec<_>>(), [Some("m1"), Some("m2")]);
}

#[tokio::test]
async fn run_streaming_async_includes_chat_history_in_messages_to_chat_client_async() {
    let client = FakeClient::new([say("response 1"), say("response 2")]);
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let session = Session::new();
    for text in ["test 1", "test 2"] {
        play(agent.run(text).session(&session), true).await.unwrap();
    }
    assert_eq!(sent(&client), ["test 1", "response 1", "test 2"]);
}

#[tokio::test]
async fn run_streaming_async_uses_chat_history_provider_when_no_conversation_id_returned_by_chat_client_async()
 {
    let client = FakeClient::new([vec![part("wh", None), part("at?", None)]]);
    let agent = ChatAgent::builder(client).build().unwrap();
    let session = Session::new();
    play(agent.run("test").session(&session), true)
        .await
        .unwrap();
    assert_eq!(texts(&saved_history(&session)), ["test", "what?"]);
}

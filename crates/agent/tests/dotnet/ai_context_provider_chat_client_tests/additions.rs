//! What providers add to a request. .NET puts them around the model client, here the agent has them.

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{Content, Message};
use agent_framework_core::{AgentExt as _, ChatRequest, ContextProvider, Instructions, Tool, Turn};
use agent_framework_testkit::{FakeClient, in_time, say, tool, update};
use futures_util::StreamExt as _;

type Change = Box<dyn Fn(&mut Turn) + Send + Sync>;

/// A provider that changes the turn.
struct Adds(&'static str, Change);

impl ContextProvider for Adds {
    fn id(&self) -> &str {
        self.0
    }

    fn before_run<'a>(
        &'a self,
        turn: &'a mut Turn,
    ) -> agent_framework_core::BoxFuture<'a, agent_framework_core::types::Result<()>> {
        (self.1)(turn);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// A provider that adds one system message.
fn says(id: &'static str, text: &'static str) -> Adds {
    Adds(
        id,
        Box::new(move |turn| turn.add_messages(id, [Message::system(text)])),
    )
}

/// The one request that the model gets from an agent with these providers.
async fn request(providers: Vec<Adds>) -> ChatRequest {
    let client = FakeClient::new([say("Response")]);
    let agent = ChatAgent::builder(client.clone());
    let agent = providers
        .into_iter()
        .fold(agent, ChatAgentBuilder::provider);
    let agent = agent.build().unwrap();
    assert_eq!(
        in_time(agent.run("Hello")).await.unwrap().text(),
        "Response"
    );
    assert_eq!(client.calls(), 1);
    client.requests().remove(0)
}

fn texts(request: &ChatRequest) -> Vec<String> {
    request.messages.visible().map(Message::text).collect()
}

#[tokio::test]
async fn get_response_async_single_provider_enriches_messages_async() {
    let request = request(vec![says("key1", "Extra context")]).await;
    assert_eq!(texts(&request), ["Extra context", "Hello"]);
}

#[tokio::test]
async fn get_response_async_multiple_providers_called_in_sequence_async() {
    let request = request(vec![says("key1", "From P1"), says("key2", "From P2")]).await;
    assert_eq!(texts(&request), ["From P1", "From P2", "Hello"]);
}

#[tokio::test]
async fn get_response_async_provider_enriches_tools_and_instructions_async() {
    let adds = |turn: &mut Turn| {
        turn.add_instructions("Extra instructions");
        turn.add_tool(tool("provided", &[], |_| "ok".to_owned()));
    };
    let request = request(vec![Adds("key1", Box::new(adds))]).await;
    let expected = Instructions::Text("Extra instructions".to_owned());
    assert_eq!(request.options.instructions, Some(expected));
    let tools: Vec<_> = request.options.tools.iter().map(Tool::name).collect();
    assert_eq!(tools, ["provided"]);
}

/// .NET adds the providers in the builder of a client, here it is the builder of the agent.
#[tokio::test]
async fn use_extension_creates_working_pipeline_async() {
    let request = request(vec![says("key1", "Pipeline context")]).await;
    assert_eq!(texts(&request).len(), 2);
}

#[tokio::test]
async fn get_streaming_response_async_single_provider_enriches_and_streams_async() {
    let parts = ["Part1", "Part2"].map(|text| update(vec![Content::text(text)]));
    let client = FakeClient::new([parts.to_vec()]);
    let agent = ChatAgent::builder(client.clone()).provider(says("key1", "Extra context"));
    let agent = agent.build().unwrap();
    let mut stream = agent.run("Hello").stream();
    let mut updates = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        updates.push(update.unwrap().text());
    }
    // The end of the stream can be an empty update, as in Python.
    updates.retain(|text| !text.is_empty());
    assert_eq!(updates, ["Part1", "Part2"]);
    assert_eq!(texts(&client.requests()[0]), ["Extra context", "Hello"]);
}

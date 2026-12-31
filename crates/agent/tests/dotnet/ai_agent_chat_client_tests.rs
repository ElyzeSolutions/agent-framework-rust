//! An agent as a chat client.

mod answers;
mod chains;
mod refusals;
mod requests;

use agent_framework_agent::{AgentClient, ChatAgent};
use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Error, Message};
use agent_framework_core::{
    ChatClient as _, ChatOptions, ChatRequest, Delivery, RunRequest, Session,
};
use agent_framework_testkit::{Act, ActingAgent, FakeClient, in_time};
use futures_util::StreamExt as _;

/// The id that the program gives to the conversation.
const OWN: &str = "adapter-conversation";
const BOTH: [Delivery; 2] = [Delivery::Whole, Delivery::Streamed];

/// A request, perhaps with the id of a conversation.
fn ask(text: &str, id: Option<&str>) -> ChatRequest {
    let options = ChatOptions {
        conversation_id: id.map(str::to_owned),
        temperature: Some(0.25),
        ..ChatOptions::default()
    };
    ChatRequest::new(vec![Message::user(text)], options)
}

async fn whole(client: &AgentClient, request: ChatRequest) -> ChatResponse {
    try_whole(client, request).await.unwrap()
}

async fn try_whole(client: &AgentClient, request: ChatRequest) -> Result<ChatResponse, Error> {
    let stream = client.respond(request.with_delivery(Delivery::Whole));
    in_time(stream.finish()).await
}

/// All updates and the final answer.
async fn read(
    client: &AgentClient,
    request: ChatRequest,
) -> (Vec<ChatResponseUpdate>, ChatResponse) {
    let mut stream = client.respond(request.with_delivery(Delivery::Streamed));
    let updates = in_time(stream.by_ref().collect::<Vec<_>>()).await;
    let updates = updates.into_iter().map(Result::unwrap).collect();
    (updates, in_time(stream.finish()).await.unwrap())
}

/// A client of a small agent with a session, and the id of this file.
fn bound(agent: &ActingAgent) -> AgentClient {
    let client = AgentClient::new(agent.clone());
    client.with_conversation(Session::new(), OWN).unwrap()
}

/// The last request that the agent got.
fn last(agent: &ActingAgent) -> RunRequest {
    agent.requests().pop().unwrap()
}

fn saying(text: &str) -> ActingAgent {
    ActingAgent::new(Act::say(text))
}

fn agent_of(model: &FakeClient) -> ChatAgent {
    ChatAgent::builder(model.clone()).build().unwrap()
}

fn ids(updates: &[ChatResponseUpdate]) -> Vec<Option<&str>> {
    let ids = updates
        .iter()
        .map(|update| update.conversation_id.as_deref());
    ids.collect()
}

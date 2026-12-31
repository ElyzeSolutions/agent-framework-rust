//! Tests of the layers around a model client that do not come from Microsoft.
#![cfg(test)]

mod cache;
mod cache_store;
#[cfg(feature = "schema")]
mod decisions;
mod images;
#[path = "../common/live.rs"]
mod live;
mod offers;
mod realtime;
mod reduced;
mod routing;
mod tools;

use agent_framework_core::types::{ChatResponse, Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery};
use agent_framework_testkit::in_time;

fn request(text: &str) -> ChatRequest {
    ChatRequest::new(vec![Message::user(text)], ChatOptions::default())
        .with_delivery(Delivery::Whole)
}

async fn ask(client: &dyn ChatClient, request: ChatRequest) -> Result<ChatResponse> {
    in_time(client.respond(request).finish()).await
}

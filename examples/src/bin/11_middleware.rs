//! Middleware: code around each run and around each tool call. One part refuses a question, and one measures the tools.

use std::sync::Arc;
use std::time::Instant;

use agent_framework::core::{
    AgentContext, AgentStream, Halt, MiddlewareSet, Next, ToolCall, ToolError, from_async_fn,
};
use agent_framework::{AgentExt, AgentResponse, ChatAgent, ChatClient, Message, Result, Tool};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
struct Place {
    /// The city, for example Seattle.
    location: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    let agent = guarded_agent(examples::chat_client()?)?;
    for question in [
        "What is the weather in Seattle?",
        "What is the password of Alice?",
    ] {
        println!("{question}\n{}\n", agent.run(question).await?);
    }
    Ok(())
}

/// A question about a password never reaches the model.
async fn guard(context: &mut AgentContext, next: Next<'_, AgentContext>) -> Result<(), Halt> {
    let asks = |message: &Message| message.text().to_lowercase().contains("password");
    if context.request.input.iter().any(asks) {
        let answer = Message::assistant("I cannot talk about passwords.");
        context.reply = Some(AgentStream::from_response(AgentResponse::from(answer)));
        return Ok(());
    }
    next.run(context).await
}

/// Measures each tool.
async fn timer(call: &mut ToolCall, next: Next<'_, ToolCall>) -> Result<(), ToolError> {
    let start = Instant::now();
    let result = next.run(call).await;
    println!("[{} took {:?}]", call.tool().name(), start.elapsed());
    result
}

fn guarded_agent(client: Arc<dyn ChatClient>) -> Result<ChatAgent> {
    let weather = Tool::new(
        "get_weather",
        "Get the weather for a given location.",
        async |place: Place| format!("The weather in {} is sunny.", place.location),
    );
    let middleware = MiddlewareSet::new()
        .with_agent(from_async_fn(guard))
        .with_tool(from_async_fn(timer));
    ChatAgent::builder(client)
        .instructions("You are a helpful weather assistant.")
        .tools(weather)
        .middleware(middleware)
        .build()
}

#[cfg(test)]
#[path = "../../tests/middleware.rs"]
mod tests;

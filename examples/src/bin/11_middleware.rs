//! Middleware: code around each run and around each tool call. One part refuses a question, and one measures the tools.

use std::sync::Arc;
use std::time::Instant;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, Message, Result};
use agent_framework_core::{
    AgentContext, AgentExt, AgentStream, ChatClient, MiddlewareSet, Tool, ToolCall, from_fn,
};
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

fn guarded_agent(client: Arc<dyn ChatClient>) -> Result<ChatAgent> {
    let guard = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            let asks = |message: &Message| message.text().to_lowercase().contains("password");
            if context.request.input.iter().any(asks) {
                // Without `next`, the model never sees the question.
                let answer = Message::assistant("I cannot talk about passwords.");
                context.reply = Some(AgentStream::from_response(AgentResponse::from(answer)));
                return Ok(());
            }
            next.run(context).await
        })
    });
    let timer = from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            let start = Instant::now();
            let result = next.run(call).await;
            println!("[{} took {:?}]", call.tool().name(), start.elapsed());
            result
        })
    });
    let weather = Tool::new(
        "get_weather",
        "Get the weather for a given location.",
        async |place: Place| format!("The weather in {} is sunny.", place.location),
    );
    ChatAgent::builder_with(client)
        .instructions("You are a helpful weather assistant.")
        .tools(weather)
        .middleware(MiddlewareSet::new().with_agent(guard).with_tool(timer))
        .build()
}

#[cfg(test)]
#[path = "../../tests/middleware.rs"]
mod tests;

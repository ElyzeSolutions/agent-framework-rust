//! A live answer: the text arrives in parts, while the model writes it.

use std::io::{self, Write};
use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient};
use futures_util::StreamExt;

#[tokio::main]
async fn main() -> Result<()> {
    let whole = tell(examples::chat_client()?, |part| {
        print!("{part}");
        // The terminal shows a line only when it is complete, or after a flush.
        let _ = io::stdout().flush();
    })
    .await?;
    println!("\n({} characters)", whole.chars().count());
    Ok(())
}

async fn tell(client: Arc<dyn ChatClient>, mut show: impl FnMut(&str)) -> Result<String> {
    let agent = ChatAgent::builder_with(client)
        .instructions("You tell short stories.")
        .build()?;
    let mut stream = agent.run("Tell me a story about a lighthouse.").stream();
    while let Some(update) = stream.next().await {
        show(&update?.text());
    }
    // The whole answer, with its messages and the token counts.
    let answer = stream.finish().await?;
    Ok(answer.text())
}

#[cfg(test)]
#[path = "../../tests/streaming.rs"]
mod tests;

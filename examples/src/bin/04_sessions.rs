//! A conversation: the session keeps the messages, and a store keeps the session until the next start of the program.

use std::path::Path;
use std::sync::Arc;

use agent_framework_agent::{ChatAgent, FileSessionStore, SessionKey, SessionStore};
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, ChatClient};

#[tokio::main]
async fn main() -> Result<()> {
    let folder = std::env::temp_dir().join("agent-framework-examples");
    for answer in talk(examples::chat_client()?, &folder).await? {
        println!("{answer}\n");
    }
    println!("The session is in {}", folder.display());
    Ok(())
}

async fn talk(client: Arc<dyn ChatClient>, folder: &Path) -> Result<Vec<String>> {
    let agent = ChatAgent::builder_with(client)
        .instructions("You are a friendly assistant. Keep your answers brief.")
        .build()?;
    let store = FileSessionStore::new(folder)?;
    let key = SessionKey::new("alice")?;

    // The second start of the program finds the session of the first one.
    let session = store.load_or_new(&key).await?;
    let first = agent
        .run("My name is Alice and I love hiking.")
        .session(&session);
    let first = first.await?.text();
    let second = agent
        .run("What do you remember about me?")
        .session(&session);
    let second = second.await?.text();
    store.save(&key, &session).await?;
    Ok(vec![first, second])
}

#[cfg(test)]
#[path = "../../tests/sessions.rs"]
mod tests;

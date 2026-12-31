//! A memory: a context provider learns the name of the person and tells it to the model in each later run.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{
    AgentExt, BoxFuture, ChatClient, ContextProvider, FinishedTurn, Session, Turn,
};

/// One provider serves many sessions, so the name is in the session and not here.
struct UserMemory;

const USER_NAME: &str = "user_memory";

impl ContextProvider for UserMemory {
    fn id(&self) -> &str {
        USER_NAME
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let name: Option<String> = turn.session.get(USER_NAME)?;
            turn.add_instructions(match name {
                Some(name) => format!("The user's name is {name}. Address them by name."),
                None => "Ask for the user's name.".to_owned(),
            });
            Ok(())
        })
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            for message in &turn.input {
                if let Some(name) = name_in(&message.text()) {
                    turn.session.set(USER_NAME, name);
                }
            }
            Ok(())
        })
    }
}

/// The word after "my name is".
fn name_in(text: &str) -> Option<String> {
    let (_, rest) = text.split_once("y name is ")?;
    let name = rest.split(|sign: char| !sign.is_alphabetic()).next()?;
    (!name.is_empty()).then(|| name.to_owned())
}

#[tokio::main]
async fn main() -> Result<()> {
    for answer in talk(examples::chat_client()?).await? {
        println!("{answer}\n");
    }
    Ok(())
}

async fn talk(client: Arc<dyn ChatClient>) -> Result<Vec<String>> {
    let agent = ChatAgent::builder_with(client)
        .instructions("You are a friendly assistant.")
        .provider(UserMemory)
        .build()?;
    let session = Session::new();
    let mut answers = Vec::new();
    for question in [
        "Hello! What is the square root of 9?",
        "My name is Alice",
        "What is 2 + 2?",
    ] {
        answers.push(agent.run(question).session(&session).await?.text());
    }
    Ok(answers)
}

#[cfg(test)]
#[path = "../../tests/memory.rs"]
mod tests;

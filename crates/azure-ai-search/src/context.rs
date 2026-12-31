//! Gives the model what the service finds for the question of a run.

mod answer;
mod index;
mod knowledge;
mod options;
mod semantic;

use agent_framework_core::Turn;
use agent_framework_types::{Error, ErrorKind, Message, Result, Role};

use crate::connection::check_name;

pub use knowledge::{KnowledgeBaseContext, KnowledgeBaseContextBuilder};
pub use options::{KnowledgeModel, KnowledgeOutput, KnowledgeSource, RetrievalEffort};
pub use semantic::{AzureSearchContext, AzureSearchContextBuilder};

/// The id of a provider and the text before what it found.
#[derive(Debug, Clone)]
struct Frame {
    id: String,
    prompt: String,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            id: "azure_ai_search".to_owned(),
            prompt: "Use the following context to answer the question:".to_owned(),
        }
    }
}

impl Frame {
    /// Adds what was found to a run. Nothing found adds nothing.
    fn add(&self, turn: &mut Turn, found: Vec<Message>) {
        if !found.is_empty() {
            let prompt = Message::user(self.prompt.as_str());
            turn.add_messages(&self.id, std::iter::once(prompt).chain(found));
        }
    }
}

/// True when a person or the model wrote the message. Other messages are no question.
fn is_talk(message: &Message) -> bool {
    message.role == Role::USER || message.role == Role::ASSISTANT
}

/// The text of a message. `None` when there is nothing to read in it.
fn text_of(message: &Message) -> Option<String> {
    let text = message.text();
    (!text.trim().is_empty()).then_some(text)
}

fn wrong<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, text))
}

/// Checks a name, and says which one is wrong.
fn check(what: &str, name: String) -> Result<String> {
    match check_name(&name) {
        Ok(()) => Ok(name),
        Err(error) => wrong(format!("The {what} cannot be used. {error}")),
    }
}

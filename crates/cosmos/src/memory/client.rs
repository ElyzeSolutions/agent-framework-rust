//! What an agent needs from a memory service.

use std::path::Path;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use serde_json::Value;

use super::steps::{Cadence, MemoryProcessor};
use crate::{Environment, TokenCredential};

/// A kind of memory that a search can return.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MemoryKind {
    /// Something that is true about the person.
    Fact,
    /// How the person wants things to be done.
    Procedural,
    /// Something that happened.
    Episodic,
}

impl MemoryKind {
    /// The name in documents.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fact => "fact",
            Self::Procedural => "procedural",
            Self::Episodic => "episodic",
        }
    }
}

/// Something that the service knows about a person.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct Memory {
    /// The text.
    pub content: String,
    /// The name of its kind, for example `fact`.
    pub kind: Option<String>,
    /// How sure the service is, from 0 to 1.
    pub confidence: Option<f64>,
}

impl Memory {
    /// A memory without other data.
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            ..Self::default()
        }
    }

    /// Adds its kind and how sure the service is.
    #[must_use]
    pub fn with(mut self, kind: impl Into<String>, confidence: f64) -> Self {
        self.kind = Some(kind.into());
        self.confidence = Some(confidence);
        self
    }

    /// Reads a document. A missing field is empty, and a confidence can be a text.
    #[must_use]
    pub fn from_document(document: &Value) -> Self {
        let text = |name| {
            document
                .get(name)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let confidence = document.get("confidence").and_then(|value| {
            let parsed = || value.as_str()?.trim().parse().ok();
            value.as_f64().or_else(parsed)
        });
        Self {
            content: text("content").unwrap_or_default(),
            kind: text("type").or_else(|| text("memory_type")),
            confidence,
        }
    }
}

/// A question to the memory of one person.
#[derive(Debug, Clone, PartialEq)]
pub struct MemorySearch {
    /// What the memories must be about.
    pub text: String,
    /// Whose memories.
    pub user_id: String,
    /// The largest number of memories.
    pub top_k: u32,
    /// The kinds. Procedures are not among them: they have their own operation.
    pub kinds: Vec<MemoryKind>,
    /// Memories below this confidence do not count.
    pub min_confidence: f64,
}

/// One message of a conversation, from which the service can learn.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemoryTurn {
    /// Who the conversation is with.
    pub user_id: String,
    /// The conversation.
    pub thread_id: String,
    /// `user`, `agent` or `system`.
    pub role: String,
    /// The text.
    pub content: String,
}

impl MemoryTurn {
    /// One message of a conversation.
    #[must_use]
    pub fn new(
        user_id: impl Into<String>,
        thread_id: impl Into<String>,
        role: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            user_id: user_id.into(),
            thread_id: thread_id.into(),
            role: role.into(),
            content: content.into(),
        }
    }
}

/// A memory service.
///
/// Each operation is about one user. An implementation never returns something of another one.
pub trait MemoryClient: Send + Sync {
    /// The best memories for a text, the best one first.
    fn search<'a>(&'a self, search: &'a MemorySearch) -> BoxFuture<'a, Result<Vec<Memory>>>;

    /// The procedures that apply to a task, as one text. It is empty when there are none.
    fn procedural_context<'a>(
        &'a self,
        user_id: &'a str,
        task: &'a str,
    ) -> BoxFuture<'a, Result<String>>;

    /// What the service knows about a person in general.
    fn user_summary<'a>(&'a self, user_id: &'a str) -> BoxFuture<'a, Result<Option<String>>>;

    /// Stores a message. Learning from it goes on in the background.
    fn add_turn<'a>(&'a self, turn: &'a MemoryTurn) -> BoxFuture<'a, Result<()>>;

    /// Creates what the service needs when it does not exist.
    fn create_memory_store(&self) -> BoxFuture<'_, Result<()>>;

    /// Checks that everything exists. It only reads.
    fn validate(&self) -> BoxFuture<'_, Result<()>>;

    /// Learns with the prompts of this folder.
    fn use_prompts(&self, folder: &Path) {
        let _ = folder;
    }

    /// Waits for the work in the background.
    fn flush(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }

    /// Ends the work with the service.
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }
}

/// The checked settings of a client that the provider makes itself.
#[derive(Clone)]
#[non_exhaustive]
pub struct MemoryConnection {
    /// The address of the account.
    pub cosmos_endpoint: String,
    /// The database.
    pub cosmos_database: String,
    /// The address of the model service.
    pub foundry_endpoint: String,
    /// The deployment that makes vectors.
    pub embedding_model: String,
    /// The deployment that learns.
    pub chat_model: String,
    /// The identity for both services.
    pub credential: Option<Arc<dyn TokenCredential>>,
    /// How often the service learns. `None`: the environment or the defaults decide.
    pub cadence: Option<Cadence>,
    /// What learns.
    pub processor: Option<Arc<dyn MemoryProcessor>>,
    /// The name of the program in requests.
    pub user_agent: String,
    /// Where other settings come from.
    pub environment: Environment,
}

/// Makes a client from checked settings.
pub type ClientFactory =
    Arc<dyn Fn(MemoryConnection) -> Result<Arc<dyn MemoryClient>> + Send + Sync>;

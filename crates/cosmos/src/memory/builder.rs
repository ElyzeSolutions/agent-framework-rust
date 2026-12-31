//! The settings of a memory.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};

use super::client::{ClientFactory, MemoryClient, MemoryConnection, MemoryKind};
use super::steps::{Cadence, MemoryProcessor};
use super::{CosmosMemory, DEFAULT_CONTEXT_PROMPT, MemoryStore, USER_AGENT};
use crate::environment::{require, resolve};
use crate::{Environment, TokenCredential};

/// Collects the settings of a [`CosmosMemory`].
///
/// Give it a [`memory_client`](Self::memory_client), or the settings of the connection. A missing setting comes from the
/// environment: `COSMOS_ENDPOINT`, `COSMOS_DATABASE` (else `ai_memory`), `FOUNDRY_PROJECT_ENDPOINT` or `FOUNDRY_ENDPOINT`,
/// `EMBEDDING_MODEL` and `CHAT_MODEL`.
#[must_use]
pub struct CosmosMemoryBuilder {
    source_id: String,
    memory_client: Option<Arc<dyn MemoryClient>>,
    top_k: i64,
    min_confidence: f64,
    memory_kinds: Vec<MemoryKind>,
    context_prompt: String,
    auto_extract: bool,
    cadence: Option<Cadence>,
    prompts: Option<PathBuf>,
    cosmos_endpoint: Option<String>,
    cosmos_database: Option<String>,
    foundry_endpoint: Option<String>,
    embedding_model: Option<String>,
    chat_model: Option<String>,
    credential: Option<Arc<dyn TokenCredential>>,
    processor: Option<Arc<dyn MemoryProcessor>>,
    factory: Option<ClientFactory>,
    environment: Environment,
}

impl Default for CosmosMemoryBuilder {
    fn default() -> Self {
        Self {
            source_id: "cosmos_memory".into(),
            memory_client: None,
            top_k: 5,
            min_confidence: 0.7,
            memory_kinds: Vec::new(),
            context_prompt: DEFAULT_CONTEXT_PROMPT.into(),
            auto_extract: true,
            cadence: None,
            prompts: None,
            cosmos_endpoint: None,
            cosmos_database: None,
            foundry_endpoint: None,
            embedding_model: None,
            chat_model: None,
            credential: None,
            processor: None,
            factory: None,
            environment: Environment::process(),
        }
    }
}

impl CosmosMemoryBuilder {
    /// The name of the provider in an agent, and the key of its state in a session. The default is `cosmos_memory`.
    pub fn source_id(mut self, id: impl Into<String>) -> Self {
        self.source_id = id.into();
        self
    }

    /// Uses a client of the program. Then the settings of the connection do not count, and the provider never closes it.
    pub fn memory_client(mut self, client: Arc<dyn MemoryClient>) -> Self {
        self.memory_client = Some(client);
        self
    }

    /// The largest number of memories in one run. The default is 5.
    pub fn top_k(mut self, count: i64) -> Self {
        self.top_k = count;
        self
    }

    /// Memories below this confidence do not count, from 0 to 1. The default is 0.7.
    pub fn min_confidence(mut self, confidence: f64) -> Self {
        self.min_confidence = confidence;
        self
    }

    /// The kinds of memories that the model gets. The default, also for an empty list, is facts and procedures.
    pub fn memory_kinds(mut self, kinds: impl IntoIterator<Item = MemoryKind>) -> Self {
        self.memory_kinds = kinds.into_iter().collect();
        self
    }

    /// The text before the memories. The default is [`DEFAULT_CONTEXT_PROMPT`].
    pub fn context_prompt(mut self, prompt: impl Into<String>) -> Self {
        self.context_prompt = prompt.into();
        self
    }

    /// `false`: store the turns, but learn nothing from them.
    pub fn auto_extract(mut self, extract: bool) -> Self {
        self.auto_extract = extract;
        self
    }

    /// How often the service learns.
    pub fn cadence(mut self, cadence: Cadence) -> Self {
        self.cadence = Some(cadence);
        self
    }

    /// A folder with the prompts for learning.
    pub fn prompts(mut self, folder: impl Into<PathBuf>) -> Self {
        self.prompts = Some(folder.into());
        self
    }

    /// The address of the Azure Cosmos DB account.
    pub fn cosmos_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.cosmos_endpoint = Some(endpoint.into());
        self
    }

    /// The database.
    pub fn cosmos_database(mut self, name: impl Into<String>) -> Self {
        self.cosmos_database = Some(name.into());
        self
    }

    /// The address of the project in Microsoft Foundry.
    pub fn foundry_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.foundry_endpoint = Some(endpoint.into());
        self
    }

    /// The deployment that makes vectors.
    pub fn embedding_model(mut self, name: impl Into<String>) -> Self {
        self.embedding_model = Some(name.into());
        self
    }

    /// The deployment that learns.
    pub fn chat_model(mut self, name: impl Into<String>) -> Self {
        self.chat_model = Some(name.into());
        self
    }

    /// The identity for Azure Cosmos DB and for the model service.
    pub fn credential(mut self, credential: Arc<dyn TokenCredential>) -> Self {
        self.credential = Some(credential);
        self
    }

    /// What learns from the turns. Without it the provider only stores them, and a processor outside can learn.
    pub fn processor(mut self, processor: Arc<dyn MemoryProcessor>) -> Self {
        self.processor = Some(processor);
        self
    }

    /// Makes the client from the checked settings. Without it the client is a [`MemoryStore`].
    pub fn client_factory(
        mut self,
        factory: impl Fn(MemoryConnection) -> Result<Arc<dyn MemoryClient>> + Send + Sync + 'static,
    ) -> Self {
        self.factory = Some(Arc::new(factory));
        self
    }

    /// Reads missing settings from here instead of the process.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// Checks the settings. It sends nothing.
    ///
    /// # Errors
    ///
    /// A setting is missing or has a value that is not possible.
    pub fn build(mut self) -> Result<CosmosMemory> {
        let invalid = |text: &str| Error::new(ErrorKind::InvalidValue, text);
        let top_k = u32::try_from(self.top_k).ok().filter(|count| *count > 0);
        let top_k = top_k.ok_or_else(|| invalid("top_k must be greater than 0"))?;
        // It is also false for a number that is no number.
        if !(0.0..=1.0).contains(&self.min_confidence) {
            return Err(invalid("min_confidence must be between 0.0 and 1.0"));
        }
        if self.memory_kinds.is_empty() {
            self.memory_kinds = vec![MemoryKind::Fact, MemoryKind::Procedural];
        }
        let given = self.memory_client.take();
        let owns_client = given.is_none();
        let client = if let Some(client) = given {
            self.warn_about_ignored();
            self.prompts = None;
            client
        } else {
            self.make_client()?
        };
        Ok(CosmosMemory {
            source_id: self.source_id,
            client,
            owns_client,
            top_k,
            min_confidence: self.min_confidence,
            memory_kinds: self.memory_kinds,
            context_prompt: self.context_prompt,
            auto_extract: self.auto_extract,
            prompts: self.prompts,
        })
    }

    fn warn_about_ignored(&self) {
        let ignored: Vec<_> = [
            (!self.auto_extract, "auto_extract=False"),
            (self.cadence.is_some(), "processor_config"),
            (self.prompts.is_some(), "prompts_dir"),
        ]
        .into_iter()
        .filter_map(|(is_set, name)| is_set.then_some(name))
        .collect();
        if ignored.is_empty() {
            return;
        }
        let verb = if ignored.len() == 1 { "is" } else { "are" };
        // Safe in a log: `join` gives the names of settings, and `verb` is a word of this function.
        tracing::warn!(
            "{} {verb} ignored when memory_client is supplied; configure the client instead.",
            ignored.join(", ")
        );
    }

    fn make_client(&mut self) -> Result<Arc<dyn MemoryClient>> {
        let environment = &self.environment;
        let name = "COSMOS_ENDPOINT";
        let cosmos_endpoint = require(
            environment,
            "cosmos_endpoint",
            self.cosmos_endpoint.take(),
            &[name],
        )?;
        let names = ["FOUNDRY_PROJECT_ENDPOINT", "FOUNDRY_ENDPOINT"];
        let foundry_endpoint = require(
            environment,
            "foundry_endpoint",
            self.foundry_endpoint.take(),
            &names,
        )?;
        let name = "EMBEDDING_MODEL";
        let embedding_model = require(
            environment,
            "embedding_model",
            self.embedding_model.take(),
            &[name],
        )?;
        let chat_model = require(
            environment,
            "chat_model",
            self.chat_model.take(),
            &["CHAT_MODEL"],
        )?;
        let database = resolve(
            environment,
            self.cosmos_database.take(),
            &["COSMOS_DATABASE"],
        );
        let cadence = if self.auto_extract {
            self.cadence
        } else {
            Some(self.cadence.unwrap_or_default().without_extraction())
        };
        let connection = MemoryConnection {
            cosmos_endpoint,
            cosmos_database: database.unwrap_or_else(|| "ai_memory".into()),
            foundry_endpoint,
            embedding_model,
            chat_model,
            credential: self.credential.take(),
            cadence,
            processor: self.processor.take(),
            user_agent: USER_AGENT.into(),
            environment: environment.clone(),
        };
        match &self.factory {
            Some(factory) => factory(connection),
            None => Ok(Arc::new(MemoryStore::connect(connection)?)),
        }
    }
}

impl fmt::Debug for CosmosMemoryBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CosmosMemoryBuilder")
            .field("source_id", &self.source_id)
            .field("top_k", &self.top_k)
            .field("memory_kinds", &self.memory_kinds)
            .finish_non_exhaustive()
    }
}

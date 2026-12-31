//! A memory service on the containers of the Python toolkit `azure-cosmos-agent-memory`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Clock, SystemClock};
use agent_framework_transport::iso_time;
use http::HeaderValue;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::client::{Memory, MemoryClient, MemoryConnection, MemoryKind, MemorySearch, MemoryTurn};
use super::containers::{self, COUNTERS, MEMORIES, SUMMARIES, TURNS};
use super::embed::{Embedder, FoundryEmbedder};
use super::procedures;
use super::steps::{Cadence, Learning, MemoryProcessor};
use crate::{
    Container, CosmosClient, CosmosErrorKind, Credential, Environment, Operation, PartitionKey,
    Query, RestClient, Scope,
};

/// A replaced memory stays as a record, but it is not true any more.
const IS_CURRENT: &str = "(NOT IS_DEFINED(c.superseded_by) OR IS_NULL(c.superseded_by))";

/// Reads and writes memories in Azure Cosmos DB.
///
/// It stores turns, searches by meaning, and reads procedures and summaries. The documents are the ones of the Python toolkit, so
/// both can work on the same database. To learn new memories it needs a [`MemoryProcessor`], or a processor of the toolkit that
/// runs outside.
pub struct MemoryStore {
    client: Arc<dyn CosmosClient>,
    database: String,
    embedder: Arc<dyn Embedder>,
    processor: Option<Arc<dyn MemoryProcessor>>,
    cadence: Cadence,
    environment: Environment,
    dimensions: u32,
    clock: Arc<dyn Clock>,
    chat_model: Option<String>,
    prompts: Mutex<Option<PathBuf>>,
    /// How many pieces of work run in the background.
    running: watch::Sender<usize>,
}

impl MemoryStore {
    /// Uses this database.
    pub fn new(
        client: Arc<dyn CosmosClient>,
        database: impl Into<String>,
        embedder: Arc<dyn Embedder>,
    ) -> Self {
        Self {
            client,
            database: database.into(),
            embedder,
            processor: None,
            cadence: Cadence::default(),
            environment: Environment::process(),
            dimensions: containers::DIMENSIONS,
            clock: Arc::new(SystemClock),
            chat_model: None,
            prompts: Mutex::default(),
            running: watch::Sender::new(0),
        }
    }

    /// Connects with checked settings. It sends nothing yet.
    ///
    /// # Errors
    ///
    /// An address is not possible, or there is no credential.
    pub fn connect(connection: MemoryConnection) -> Result<Self> {
        let credential = connection.credential.ok_or_else(|| {
            let text = "The setting 'credential' is missing. Give it to the builder.";
            Error::new(ErrorKind::SettingNotFound, text)
        })?;
        let user_agent = HeaderValue::from_str(&connection.user_agent).map_err(|error| {
            let text = "The name of the program has a letter that a header cannot have.";
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        })?;
        let identity = Credential::Token(Arc::clone(&credential));
        let client = RestClient::connect(&connection.cosmos_endpoint, identity)?;
        let client = client.with_user_agent(user_agent);
        let endpoint = &connection.foundry_endpoint;
        let embedder = FoundryEmbedder::connect(endpoint, connection.embedding_model, credential)?;
        let mut store = Self::new(
            Arc::new(client),
            connection.cosmos_database,
            Arc::new(embedder),
        );
        store.processor = connection.processor;
        store.cadence = connection.cadence.unwrap_or_default();
        store.environment = connection.environment;
        store.chat_model = Some(connection.chat_model);
        Ok(store)
    }

    /// Learns with this processor.
    #[must_use]
    pub fn with_processor(mut self, processor: Arc<dyn MemoryProcessor>) -> Self {
        self.processor = Some(processor);
        self
    }

    /// Says how often it learns.
    #[must_use]
    pub fn with_cadence(mut self, cadence: Cadence) -> Self {
        self.cadence = cadence;
        self
    }

    /// The length of the vectors in new containers. The default is 1536.
    #[must_use]
    pub fn with_dimensions(mut self, dimensions: u32) -> Self {
        self.dimensions = dimensions;
        self
    }

    /// Reads missing settings from here instead of the process.
    #[must_use]
    pub fn with_environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// Takes the time from this clock.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    fn container(&self, name: &str) -> Result<Arc<dyn Container>> {
        Ok(self.client.container(&self.database, name)?)
    }

    async fn find(&self, search: &MemorySearch) -> Result<Vec<Memory>> {
        let mut kinds: Vec<_> = search.kinds.iter().map(|kind| kind.as_str()).collect();
        if kinds.is_empty() {
            kinds.push(MemoryKind::Fact.as_str());
        }
        let vector = self.embedder.embed(&search.text).await?;
        let distance = "VectorDistance(c.embedding, @embedding)";
        let text = format!(
            "SELECT TOP {} c.user_id, c.type, c.content, c.confidence, {distance} AS similarity_score FROM c \
             WHERE c.user_id = @user_id AND ARRAY_CONTAINS(@types, c.type) AND c.confidence >= @min_confidence \
             AND {IS_CURRENT} ORDER BY {distance}",
            search.top_k
        );
        // The memories of a person are in one partition for each conversation, so the search looks everywhere.
        let query = Query::new(text, Scope::All)
            .with("@user_id", search.user_id.as_str())
            .with("@types", json!(kinds))
            .with("@min_confidence", search.min_confidence)
            .with("@embedding", json!(vector));
        let found = self.container(MEMORIES)?.query(&query).await?;
        let score = |document: &Value| {
            let score = document.get("similarity_score").and_then(Value::as_f64);
            score.unwrap_or(f64::NEG_INFINITY)
        };
        let mut found = own(found, &search.user_id);
        // Each part of the container gives its own best ones.
        found.sort_by(|a, b| score(b).total_cmp(&score(a)));
        let top = usize::try_from(search.top_k).unwrap_or(usize::MAX);
        Ok(found.iter().take(top).map(Memory::from_document).collect())
    }

    async fn procedures(&self, user_id: &str, task: &str) -> Result<String> {
        let text = format!(
            "SELECT * FROM c WHERE c.user_id = @user_id AND c.type = @type AND c.status = @status AND {IS_CURRENT}"
        );
        let query = Query::new(text, Scope::All)
            .with("@user_id", user_id)
            .with("@type", MemoryKind::Procedural.as_str())
            .with("@status", "active");
        let found = self.container(MEMORIES)?.query(&query).await?;
        Ok(procedures::compile(own(found, user_id), task))
    }

    async fn summary(&self, user_id: &str) -> Result<Option<String>> {
        let partition = PartitionKey::levels([user_id, "__user_summary__"]);
        let text = "SELECT c.user_id, c.content FROM c WHERE c.id = @id";
        let query = Query::new(text, Scope::Partition(partition));
        let query = query.with("@id", format!("user_summary_{user_id}"));
        let found = self.container(SUMMARIES)?.query(&query).await?;
        let found = own(found, user_id).into_iter().next();
        let content = found.and_then(|found| Some(found.get("content")?.as_str()?.to_owned()));
        Ok(content)
    }

    /// Stores a turn one time: its id exists before the first try, so a second try finds the first one.
    async fn store_turn(&self, turn: &MemoryTurn) -> Result<()> {
        let fields = json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "user_id": turn.user_id,
            "thread_id": turn.thread_id,
            "role": turn.role,
            "type": "turn",
            "content": turn.content,
            "metadata": {},
            "created_at": iso_time(self.clock.wall(), 6),
            "tags": [],
            "ttl": containers::TURN_TTL,
        });
        let document: JsonMap = match fields {
            Value::Object(fields) => fields,
            _ => JsonMap::new(),
        };
        let partition = PartitionKey::levels([&turn.user_id, &turn.thread_id]);
        let container = self.container(TURNS)?;
        let operation = [Operation::Create(document)];
        let mut is_repeated = false;
        loop {
            match container.batch(&partition, &operation).await {
                Ok(_) => return Ok(()),
                Err(error) if error.kind() == CosmosErrorKind::Conflict && is_repeated => {
                    return Ok(());
                }
                Err(error) if error.kind() == CosmosErrorKind::Unclear && !is_repeated => {
                    is_repeated = true;
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn learn(&self, turn: &MemoryTurn) -> Result<()> {
        let Some(processor) = &self.processor else {
            return Ok(());
        };
        let prompts = self.prompts.lock().unwrap_or_else(PoisonError::into_inner);
        let learning = Learning {
            processor: Arc::clone(processor),
            numbers: self.cadence.resolve(&self.environment),
            counters: self.container(COUNTERS)?,
            clock: Arc::clone(&self.clock),
            chat_model: self.chat_model.clone(),
            prompts: prompts.clone(),
        };
        drop(prompts);
        let running = Running::start(&self.running);
        let turn = turn.clone();
        tokio::spawn(async move {
            learning.learn(turn).await;
            drop(running);
        });
        Ok(())
    }
}

/// Counts one piece of work until it is dropped, also when the work panics.
struct Running(watch::Sender<usize>);

impl Running {
    fn start(count: &watch::Sender<usize>) -> Self {
        count.send_modify(|count| *count += 1);
        Self(count.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count = count.saturating_sub(1));
    }
}

/// The query has the same condition. This is the second wall: a mistake in a query must not show a person the memories of another
/// one.
fn own(mut documents: Vec<Value>, user_id: &str) -> Vec<Value> {
    documents.retain(|document| document.get("user_id").and_then(Value::as_str) == Some(user_id));
    documents
}

impl MemoryClient for MemoryStore {
    fn search<'a>(&'a self, search: &'a MemorySearch) -> BoxFuture<'a, Result<Vec<Memory>>> {
        Box::pin(self.find(search))
    }

    fn procedural_context<'a>(
        &'a self,
        user_id: &'a str,
        task: &'a str,
    ) -> BoxFuture<'a, Result<String>> {
        Box::pin(self.procedures(user_id, task))
    }

    fn user_summary<'a>(&'a self, user_id: &'a str) -> BoxFuture<'a, Result<Option<String>>> {
        Box::pin(self.summary(user_id))
    }

    fn add_turn<'a>(&'a self, turn: &'a MemoryTurn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.store_turn(turn).await?;
            self.learn(turn)
        })
    }

    fn create_memory_store(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async {
            self.client.create_database(&self.database).await?;
            for spec in containers::all(self.dimensions) {
                self.client.create_container(&self.database, &spec).await?;
            }
            Ok(())
        })
    }

    fn validate(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async {
            for name in [MEMORIES, TURNS, SUMMARIES] {
                self.container(name)?.check().await.map_err(|error| {
                    let text = format!("The container '{name}' cannot be read: {error}");
                    Error::new(ErrorKind::Storage, text).with_source(error)
                })?;
            }
            Ok(())
        })
    }

    fn use_prompts(&self, folder: &Path) {
        let mut prompts = self.prompts.lock().unwrap_or_else(PoisonError::into_inner);
        *prompts = Some(folder.to_owned());
    }

    fn flush(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            // The sender lives as long as the store, so waiting cannot fail.
            let _ = self.running.subscribe().wait_for(|count| *count == 0).await;
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        self.client.close()
    }
}

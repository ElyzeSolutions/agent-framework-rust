//! The messages of conversations in a store.

mod record;
mod search;
mod times;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::transcript::{Origin, Transcript};
use agent_framework_core::{
    BoxFuture, Clock, CompactionStrategy, HistoryStore, Session, SystemClock, share,
};
use agent_framework_transport::unix_nanos;
use agent_framework_types::{Content, Error, ErrorKind, Message, Result};

pub use record::ContentsFormat;
use record::{HistoryRecord, definition};
pub use search::HistorySearch;
use times::Times;

use super::ready::Ready;
use crate::Vector;
use crate::collection::{Collection, List, UpsertOptions, wrap};
use crate::embedding::{EmbeddingClient, EmbeddingOptions};
use crate::filter::Filter;
use crate::store::{Order, VectorStore};

const PAGE: usize = 1000;

fn wrong<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, message))
}

fn wrong_answer(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::IntegrationInvalidResponse, message)
}

/// Keeps the messages of conversations in a store, one record for each message.
///
/// The ids of the application, the tenant, the agent, the provider and the session make a scope: a conversation of one scope never shows
/// a message of another one. This keeps conversations apart by accident; it is not a permission. A program with several customers also
/// needs separate rights in the database.
///
/// Saving the same message again writes the same record, when the message has an id. The records have the form of the Python version.
///
/// A save puts its messages behind all messages that are there, also when a clock is wrong or does not go. For that it reads the
/// newest record. A store that cannot order its records reads the whole session instead. Two programs that save to one session at the
/// same moment can mix their messages; the saves of one `VectorHistory` never mix.
///
/// ```
/// use agent_framework_core::History;
/// use agent_framework_vectors::InMemoryStore;
/// use agent_framework_vectors::providers::VectorHistory;
///
/// let store = InMemoryStore::new();
/// let history = VectorHistory::builder(&store, "help-desk").tenant("acme").build()?;
/// let provider = History::new(history);
/// # Ok::<(), agent_framework_types::Error>(())
/// ```
#[derive(Clone)]
pub struct VectorHistory(Arc<Inner>);

struct Inner {
    id: String,
    application: String,
    tenant: String,
    agent: String,
    format: ContentsFormat,
    embedding: Option<(Arc<dyn EmbeddingClient>, EmbeddingOptions)>,
    compaction: Option<Arc<dyn CompactionStrategy>>,
    clock: Arc<dyn Clock>,
    collection: Collection<HistoryRecord>,
    ready: Ready,
    times: Times,
}

impl fmt::Debug for VectorHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VectorHistory")
            .field("id", &self.0.id)
            .field("collection", &self.0.collection.name())
            .finish_non_exhaustive()
    }
}

/// The settings of a [`VectorHistory`].
#[must_use]
pub struct VectorHistoryBuilder<'a> {
    store: &'a dyn VectorStore,
    id: String,
    application: String,
    tenant: Option<String>,
    agent: Option<String>,
    collection: Option<String>,
    format: ContentsFormat,
    embedding: Option<(Arc<dyn EmbeddingClient>, EmbeddingOptions)>,
    compaction: Option<Arc<dyn CompactionStrategy>>,
    clock: Arc<dyn Clock>,
}

impl VectorHistory {
    /// A history for the application with this id.
    pub fn builder(
        store: &dyn VectorStore,
        application: impl Into<String>,
    ) -> VectorHistoryBuilder<'_> {
        VectorHistoryBuilder {
            store,
            id: "vector_store_history".to_owned(),
            application: application.into(),
            tenant: None,
            agent: None,
            collection: None,
            format: ContentsFormat::Json,
            embedding: None,
            compaction: None,
            clock: Arc::new(SystemClock),
        }
    }

    /// The name of the collection.
    #[must_use]
    pub fn collection_name(&self) -> &str {
        self.0.collection.name()
    }

    /// All messages of a session, the oldest one first. A compaction has no effect here.
    ///
    /// # Errors
    ///
    /// The store failed, or it has a record that nobody can read.
    pub async fn messages(&self, session: &Session) -> Result<Vec<Message>> {
        let records = self.records(session).await?;
        records.iter().map(HistoryRecord::to_message).collect()
    }

    /// Deletes the messages of a session. A message that somebody saves at the same time can stay.
    ///
    /// # Errors
    ///
    /// The store failed.
    pub async fn clear(&self, session: &Session) -> Result<()> {
        let records = self.records(session).await?;
        let keys = records.iter().map(|record| &record.id);
        self.0.collection.delete(keys).await
    }

    fn scope(&self, session: &Session) -> Filter {
        let inner = &self.0;
        Filter::all([
            Filter::eq("application_id", inner.application.as_str()),
            Filter::eq("tenant_id", inner.tenant.as_str()),
            Filter::eq("agent_id", inner.agent.as_str()),
            Filter::eq("source_id", inner.id.as_str()),
            Filter::eq("session_id", session.id()),
        ])
    }

    async fn records(&self, session: &Session) -> Result<Vec<HistoryRecord>> {
        let Inner {
            collection, ready, ..
        } = &*self.0;
        ready.ensure(collection).await?;
        let mut records: Vec<HistoryRecord> = Vec::new();
        let mut seen = HashSet::new();
        loop {
            let list = List::new()
                .filter(self.scope(session))
                .top(PAGE)
                .skip(records.len());
            let page = collection.list(list).await?;
            if page.is_empty() {
                break;
            }
            // A store that ignores `skip` would give the same page for ever.
            if !page.iter().all(|record| seen.insert(record.id.clone())) {
                return Err(wrong_answer(
                    "Vector history collection returned a duplicate record while paging.",
                ));
            }
            records.extend(page);
        }
        records.sort_by(|left, right| {
            let by_time = left.created_at.cmp(&right.created_at);
            by_time.then_with(|| left.id.cmp(&right.id))
        });
        Ok(records)
    }

    /// The time of the newest message.
    async fn newest(&self, session: &Session) -> Result<Option<i64>> {
        let newest = List::new()
            .filter(self.scope(session))
            .order_by("created_at", Order::Descending)
            .top(1);
        let records = match self.0.collection.list(newest).await {
            // Not each store can order its records.
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::Unsupported | ErrorKind::InvalidValue
                ) =>
            {
                self.records(session).await?
            }
            records => records?,
        };
        Ok(records.iter().map(|record| record.created_at).max())
    }

    async fn embed(&self, inputs: Vec<String>) -> Result<Vec<Vector>> {
        let Some((client, options)) = &self.0.embedding else {
            return Ok(Vec::new());
        };
        let inputs: Vec<_> = inputs.into_iter().map(Content::text).collect();
        let context = "Error generating vector history embeddings";
        let vectors = client.embed(&inputs, options).await;
        let vectors = vectors.map_err(|error| wrap(error, context))?;
        if vectors.len() != inputs.len() {
            return Err(wrong_answer(format!(
                "Embedding client returned {} vectors for {} values.",
                vectors.len(),
                inputs.len()
            )));
        }
        Ok(vectors
            .into_iter()
            .map(|embedding| embedding.vector)
            .collect())
    }

    async fn write(&self, session: &Session, messages: &[Message]) -> Result<()> {
        let inner = &*self.0;
        if messages.is_empty() {
            return Ok(());
        }
        inner.ready.ensure(&inner.collection).await?;
        let mut records = Vec::with_capacity(messages.len());
        let mut ids: HashMap<&str, usize> = HashMap::new();
        for message in messages {
            let id = message.message_id.as_deref().filter(|id| !id.is_empty());
            let before = id.map_or(0, |id| {
                let count = ids.entry(id).or_default();
                *count += 1;
                *count - 1
            });
            records.push(HistoryRecord::new(inner, session, message, before)?);
        }
        let known = inner
            .collection
            .get(records.iter().map(|record| &record.id))
            .await?;
        let known: HashMap<_, _> = known.iter().map(|record| (&record.id, record)).collect();
        // Each message gets its own time, so the order of the messages stays.
        let has_new = records.iter().any(|record| !known.contains_key(&record.id));
        let newest = if has_new {
            self.newest(session).await?
        } else {
            None
        };
        let times = inner
            .times
            .take(unix_nanos(inner.clock.wall()), newest, records.len());
        let times = times.ok_or_else(|| {
            let text = "The newest message of this history is in the far future, so no message can come after it.";
            Error::new(ErrorKind::Storage, text)
        })?;
        for (record, time) in records.iter_mut().zip(times) {
            record.modified_at = time;
            record.created_at = known.get(&record.id).map_or(time, |known| known.created_at);
        }
        if inner.embedding.is_some() {
            let texts = messages
                .iter()
                .map(|message| serde_json::to_string(&message.contents));
            let texts = texts.collect::<Result<_, _>>()?;
            for (record, vector) in records.iter_mut().zip(self.embed(texts).await?) {
                record.embedding = Some(vector);
            }
        }
        let options = UpsertOptions::keep_vectors();
        inner.collection.upsert_with(&records, &options).await?;
        Ok(())
    }

    /// The messages in the form for the model.
    async fn compacted(&self, messages: Vec<Message>) -> Result<Vec<Message>> {
        let Some(strategy) = &self.0.compaction else {
            return Ok(messages);
        };
        let mut transcript = Transcript::new();
        let id: Arc<str> = self.0.id.as_str().into();
        for message in messages {
            transcript.push(message, Origin::History(Arc::clone(&id)));
        }
        let mut list = transcript.for_call();
        strategy.compact(&mut list).await?;
        Ok(list.visible().cloned().collect())
    }
}

impl HistoryStore for VectorHistory {
    fn id(&self) -> &str {
        &self.0.id
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        mark_feature_used(features::VECTOR_STORE_HISTORY_PROVIDER);
        Box::pin(async move { self.compacted(self.messages(session).await?).await })
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::VECTOR_STORE_HISTORY_PROVIDER);
        Box::pin(self.write(session, messages))
    }
}

impl VectorHistoryBuilder<'_> {
    /// Sets the id of the history in the agent. It belongs to the scope.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Sets the id of the tenant.
    pub fn tenant(mut self, id: impl Into<String>) -> Self {
        self.tenant = Some(id.into());
        self
    }

    /// Sets the id of the agent.
    pub fn agent(mut self, id: impl Into<String>) -> Self {
        self.agent = Some(id.into());
        self
    }

    /// Sets the name of the collection. A history with embeddings needs one: vectors of two models must not mix.
    pub fn collection(mut self, name: impl Into<String>) -> Self {
        self.collection = Some(name.into());
        self
    }

    /// Sets the form of the contents in the record.
    pub fn format(mut self, format: ContentsFormat) -> Self {
        self.format = format;
        self
    }

    /// Makes a vector for each message, so that [`HistorySearch`] can find it. The options must have the number of dimensions.
    pub fn embedder(
        mut self,
        client: impl EmbeddingClient + 'static,
        options: EmbeddingOptions,
    ) -> Self {
        self.embedding = Some((share(client, |it| it), options));
        self
    }

    /// Makes the loaded messages smaller. The store keeps all of them, and [`VectorHistory::messages`] gives all of them.
    pub fn compaction(mut self, strategy: impl CompactionStrategy + 'static) -> Self {
        self.compaction = Some(share(strategy, |it| it));
        self
    }

    /// Sets the clock, for a test.
    pub fn clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Makes the history. It makes no request.
    ///
    /// # Errors
    ///
    /// An id is empty, or the settings for the embeddings are not complete.
    pub fn build(self) -> Result<VectorHistory> {
        for (name, id) in [
            ("source_id", &self.id),
            ("application_id", &self.application),
        ] {
            if id.is_empty() {
                return wrong(format!("{name} must be a non-empty string."));
            }
        }
        let optional = [
            ("collection_name", &self.collection),
            ("tenant_id", &self.tenant),
            ("agent_id", &self.agent),
        ];
        for (name, value) in optional {
            if value.as_ref().is_some_and(String::is_empty) {
                return wrong(format!("{name} must be non-empty when supplied."));
            }
        }
        let mut dimensions = None;
        if let Some((_, options)) = &self.embedding {
            dimensions = options.dimensions;
            if dimensions.is_none() {
                return wrong("The embedding options of a history need the number of dimensions.");
            }
            options.check()?;
            if self.collection.is_none() {
                return wrong("collection_name is required when embedding_generator is supplied.");
            }
        }
        let name = self.collection.unwrap_or_else(|| {
            format!(
                "agent_framework_history_v1_{}_no_vectors",
                self.format.name()
            )
        });
        let collection = Collection::open(self.store, name.as_str(), definition(dimensions)?)?;
        Ok(VectorHistory(Arc::new(Inner {
            id: self.id,
            application: self.application,
            tenant: self.tenant.unwrap_or_default(),
            agent: self.agent.unwrap_or_default(),
            format: self.format,
            embedding: self.embedding,
            compaction: self.compaction,
            clock: self.clock,
            collection,
            ready: Ready::default(),
            times: Times::default(),
        })))
    }
}

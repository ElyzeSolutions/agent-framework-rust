//! Notes about unfinished durable turns in Azure Cosmos DB.

mod builder;
mod document;

use std::fmt;
use std::sync::Arc;
use std::time::SystemTime;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::Result;
use agent_framework_durable::journal::{JournalNote, JournalStore, SavedNote, TurnKey};
use serde_json::Value;

pub use builder::CosmosJournalBuilder;

use crate::connect::Connected;
use crate::limits::{OPERATIONS, pause};
use crate::{
    Container, CosmosError, CosmosErrorKind, ItemResult, Operation, PartitionKey, Query, Scope,
};
use document::Place;

/// So often a removal starts again when its answer is lost.
const MOST_TRIES: u32 = 6;

/// Keeps the notes about unfinished durable turns in Azure Cosmos DB, for workers on more than one machine.
///
/// Give it to [`Journal::new`](agent_framework_durable::Journal::new). Each note is one document of at most 2 MB, and each
/// conversation is one partition. The names in the documents are hashes, and the text of a note is as private as the conversation. The
/// first use creates the database and the container. The service removes a note at its end.
///
/// A worker writes a note after each step of a turn, and it pays for the size of the note each time.
///
/// The settings of the account decide nothing: each write has the condition that nobody else wrote before.
///
/// A copy uses the same connection.
#[derive(Clone)]
pub struct CosmosJournal(Arc<Connected>);

impl CosmosJournal {
    /// Starts with the default settings.
    pub fn builder() -> CosmosJournalBuilder {
        CosmosJournalBuilder::default()
    }

    /// The name of the database. It is empty when the program gave the container.
    #[must_use]
    pub fn database_name(&self) -> &str {
        &self.0.database
    }

    /// The name of the container. It is empty when the program gave the container.
    #[must_use]
    pub fn container_name(&self) -> &str {
        &self.0.container
    }

    async fn open(&self) -> Result<Arc<dyn Container>> {
        mark_feature_used(features::AZURE_COSMOS);
        self.0.open().await
    }

    async fn read_one(&self, place: &Place) -> Result<Option<SavedNote>> {
        let read = Operation::Read {
            id: place.id.clone(),
            if_match: None,
        };
        let found = self.open().await?;
        let found = match found.batch(&place.partition(), &[read]).await {
            Ok(found) => found,
            Err(error) if is_gone(&error) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let found = found.into_iter().next();
        let text = found.as_ref().and_then(|found| found.document.as_ref());
        let text = text
            .and_then(document::text)
            .ok_or_else(document::unreadable)?;
        Ok(Some(SavedNote {
            text: text.to_owned(),
            revision: revision(found)?,
        }))
    }

    async fn write_one(
        &self,
        place: &Place,
        expected: Option<&str>,
        note: JournalNote,
    ) -> Result<Option<String>> {
        // Before the first request, so a note that is too large creates no container.
        let document = document::write(place, note)?;
        let operation = match expected {
            None => Operation::Create(document),
            Some(etag) => Operation::Replace {
                id: place.id.clone(),
                document,
                if_match: Some(etag.to_owned()),
            },
        };
        let container = self.open().await?;
        match container.batch(&place.partition(), &[operation]).await {
            Ok(written) => Ok(Some(revision(written.into_iter().next())?)),
            // Somebody was faster: the note is there, has another revision, or is gone.
            Err(error)
                if error.operation().is_some()
                    && matches!(
                        error.kind(),
                        CosmosErrorKind::Conflict
                            | CosmosErrorKind::Changed
                            | CosmosErrorKind::NotFound
                    ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Removes these notes of one partition. One that is gone already, or that a worker wrote again, is no error.
    async fn remove_all(&self, partition: &PartitionKey, notes: &[Old]) -> Result<()> {
        let container = self.open().await?;
        // Each note needs at most two operations.
        for some in notes.chunks(OPERATIONS / 2) {
            let mut left: Vec<_> = some.iter().collect();
            let mut tries = 0;
            while !left.is_empty() {
                let mut operations = Vec::with_capacity(OPERATIONS);
                // The note of each operation.
                let mut places = Vec::with_capacity(OPERATIONS);
                for (place, note) in left.iter().enumerate() {
                    let before = operations.len();
                    operations.extend(note.removal());
                    places.extend((before..operations.len()).map(|_| place));
                }
                let Err(error) = container.batch(partition, &operations).await else {
                    break;
                };
                let place = error.operation().and_then(|number| places.get(number));
                match (error.kind(), place) {
                    // A batch does all or nothing, so the others need another one.
                    (CosmosErrorKind::NotFound | CosmosErrorKind::Changed, Some(place)) => {
                        left.remove(*place);
                    }
                    (CosmosErrorKind::Unclear, _) if tries + 1 < MOST_TRIES => {
                        tries += 1;
                        pause(tries).await;
                    }
                    _ => return Err(error.into()),
                }
            }
        }
        Ok(())
    }

    /// Removes the notes that a query finds.
    async fn remove_found(&self, query: Query) -> Result<()> {
        let found = self.open().await?.query(&query).await?;
        let mut found: Vec<_> = found.iter().filter_map(Old::read).collect();
        found.sort_unstable();
        for of_session in found.chunk_by(|one, next| one.session == next.session) {
            if let Some(first) = of_session.first() {
                let partition = PartitionKey::new(first.session.as_str());
                self.remove_all(&partition, of_session).await?;
            }
        }
        Ok(())
    }
}

/// A note that must go.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Old {
    session: String,
    id: String,
    /// Only this state of the note must go. `None`: each one.
    etag: Option<String>,
}

impl Old {
    fn read(document: &Value) -> Option<Self> {
        let text = |field| Some(document.get(field)?.as_str()?.to_owned());
        Some(Self {
            session: text("session")?,
            id: text("id")?,
            etag: text("_etag"),
        })
    }

    /// A deletion has no condition, so a write with one goes before it.
    fn removal(&self) -> impl Iterator<Item = Operation> {
        let check = self.etag.as_ref().map(|etag| Operation::Replace {
            id: self.id.clone(),
            document: document::empty(&self.session, &self.id),
            if_match: Some(etag.clone()),
        });
        let delete = Operation::Delete {
            id: self.id.clone(),
        };
        check.into_iter().chain([delete])
    }
}

/// The document does not exist. Without an operation, the container is missing, and that is an error.
fn is_gone(error: &CosmosError) -> bool {
    error.kind() == CosmosErrorKind::NotFound && error.operation().is_some()
}

/// The service gives each write another `ETag`.
fn revision(result: Option<ItemResult>) -> Result<String> {
    let etag = result.and_then(|result| result.etag);
    etag.ok_or_else(document::unreadable)
}

impl JournalStore for CosmosJournal {
    fn read<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<Option<SavedNote>>> {
        Box::pin(async move { self.read_one(&Place::of(key)).await })
    }

    fn write<'a>(
        &'a self,
        key: &'a TurnKey,
        expected: Option<&'a str>,
        note: JournalNote,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        Box::pin(async move { self.write_one(&Place::of(key), expected, note).await })
    }

    fn remove<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let place = Place::of(key);
            let partition = place.partition();
            let note = Old {
                session: place.session,
                id: place.id,
                etag: None,
            };
            self.remove_all(&partition, &[note]).await
        })
    }

    fn remove_session<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let session = document::hash(session);
            let scope = Scope::Partition(PartitionKey::new(session.as_str()));
            let text = "SELECT c.id, c.session FROM c WHERE c.kind = @kind";
            let query = Query::new(text, scope).with("@kind", document::KIND);
            self.remove_found(query).await
        })
    }

    /// The service does it alone, but not in a container of the program without a time to live.
    fn purge(&self, now: SystemTime) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            // A worker can go on with an old turn in this moment. Then its new note stays.
            let text =
                "SELECT c.id, c.session, c._etag FROM c WHERE c.kind = @kind AND c.expires < @now";
            let query = Query::new(text, Scope::All)
                .with("@kind", document::KIND)
                .with("@now", document::seconds(now));
            self.remove_found(query).await
        })
    }
}

impl fmt::Debug for CosmosJournal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CosmosJournal")
            .field("database", &self.0.database)
            .field("container", &self.0.container)
            .finish_non_exhaustive()
    }
}

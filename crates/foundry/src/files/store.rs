//! Stores of files that a model can search in.

use std::path::Path;
use std::time::Duration;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use http::Method;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, timeout};

use super::uploaded::Uploaded;
use super::{FilePurpose, in_path, read};
use crate::chat::FOLDER;
use crate::project::{FoundryProject, wrong};

/// The service wants it for each request about a store.
const VERSION: (&str, &str) = ("openai-beta", "assistants=v2");
const FIRST_PAUSE: Duration = Duration::from_millis(250);
const LONGEST_PAUSE: Duration = Duration::from_secs(2);
const DAY: Duration = Duration::from_hours(24);

/// How to make a vector store.
#[derive(Debug, Clone)]
pub struct VectorStoreOptions {
    /// The service deletes the store when nobody used it for this time. It counts in days, so a part of a day is a whole one. Without a
    /// value the store stays.
    pub expires_after: Option<Duration>,
    /// The longest time to wait until the service has read the files. The default is 5 minutes.
    pub limit: Duration,
}

impl Default for VectorStoreOptions {
    fn default() -> Self {
        Self {
            expires_after: None,
            limit: Duration::from_mins(5),
        }
    }
}

/// What a vector store does at the moment.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum VectorStoreStatus {
    /// The service still reads the files.
    InProgress,
    /// The model can search in the store.
    Completed,
    /// The store was not used for too long.
    Expired,
    /// A status that this version does not know.
    #[default]
    #[serde(other)]
    Other,
}

/// How many files of a store are in which state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct FileCounts {
    /// The service still reads them.
    pub in_progress: u64,
    /// The model can search in them.
    pub completed: u64,
    /// The service cannot read them.
    pub failed: u64,
    /// Somebody stopped the work on them.
    pub cancelled: u64,
    /// All files.
    pub total: u64,
}

/// A store of files that a model can search in, see [`FileSearch`](crate::tools::FileSearch).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct VectorStore {
    /// The id. The tool for the search names the store with it.
    pub id: String,
    /// The name for people.
    #[serde(default)]
    pub name: Option<String>,
    /// What the store does.
    #[serde(default)]
    pub status: VectorStoreStatus,
    /// Its files.
    #[serde(default)]
    pub file_counts: FileCounts,
}

impl FoundryProject {
    /// Uploads files, makes a store with them, and waits until the service has read them. Without a file the store is empty.
    ///
    /// The store can be complete although the service could not read each file: see [`VectorStore::file_counts`].
    ///
    /// When a file or the store fails, or when you drop the future, the uploaded files are deleted again. When the store exists already,
    /// it stays, and the error has its id.
    ///
    /// # Errors
    ///
    /// The name is empty, a file cannot be read, the project does not answer or refuses something, or the service needs more time than
    /// [`VectorStoreOptions::limit`]: then the kind is [`ErrorKind::TimedOut`].
    pub async fn create_vector_store<P: AsRef<Path>>(
        &self,
        name: &str,
        files: impl IntoIterator<Item = P>,
        options: &VectorStoreOptions,
    ) -> Result<VectorStore> {
        if name.trim().is_empty() {
            return Err(wrong("A vector store needs a name."));
        }
        let mut uploaded = Uploaded::new(self);
        for path in files {
            match self.upload_file(path, FilePurpose::Assistants).await {
                Ok(file) => uploaded.add(file.id),
                Err(error) => {
                    uploaded.delete().await;
                    return Err(error);
                }
            }
        }
        let made = self.make_store(name, uploaded.ids(), options).await;
        let store = match made {
            Ok(store) => store,
            Err(error) => {
                uploaded.delete().await;
                return Err(error);
            }
        };
        uploaded.keep();
        let store = self.wait_for(store, options.limit).await?;
        if store.file_counts.failed > 0 {
            // Safe in a log: `failed` is a number.
            tracing::warn!(
                store = store.id,
                failed = store.file_counts.failed,
                "the service could not read some files of the vector store"
            );
        }
        Ok(store)
    }

    /// Deletes a vector store. Its files stay in the project, see [`FoundryProject::delete_file`].
    ///
    /// # Errors
    ///
    /// No store can have this id, the project does not answer, or it has no such store.
    pub async fn delete_vector_store(&self, id: &str) -> Result<()> {
        self.delete("vector_stores", id, &[VERSION]).await
    }

    async fn make_store(
        &self,
        name: &str,
        files: &[String],
        options: &VectorStoreOptions,
    ) -> Result<VectorStore> {
        let mut body = JsonMap::new();
        body.insert("name".to_owned(), name.into());
        if !files.is_empty() {
            body.insert("file_ids".to_owned(), files.into());
        }
        if let Some(window) = options.expires_after {
            let days = window.as_nanos().div_ceil(DAY.as_nanos());
            let days = u64::try_from(days).unwrap_or(u64::MAX);
            let policy = json!({"anchor": "last_active_at", "days": days});
            body.insert("expires_after".to_owned(), policy);
        }
        let path = format!("{FOLDER}vector_stores");
        let body = Value::Object(body);
        mark_feature_used(features::FOUNDRY_CHAT_CLIENT);
        let made = self.call(Method::POST, &path, Some(&body), &[VERSION]);
        read(made.await?, "a vector store")
    }

    /// Asks for the store until the service has read its files.
    async fn wait_for(&self, mut store: VectorStore, limit: Duration) -> Result<VectorStore> {
        let start = Instant::now();
        let mut pause = FIRST_PAUSE;
        let path = format!("{FOLDER}vector_stores/{}", in_path(&store.id)?);
        while store.status == VectorStoreStatus::InProgress {
            let left = limit.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Err(not_ready(&store.id, limit));
            }
            sleep(pause.min(left)).await;
            let left = limit.saturating_sub(start.elapsed());
            // The last question gets a little time.
            let question = self.ask(&path, &[VERSION], pause, limit);
            let Ok(answer) = timeout(left.max(pause), question).await else {
                return Err(not_ready(&store.id, limit));
            };
            let answer = answer.and_then(|json| read(json, "a vector store"));
            store = answer.map_err(|error| {
                let text = format!(
                    "The vector store '{}' exists, but its state is not known: {}",
                    store.id,
                    error.message()
                );
                Error::new(error.kind(), text).with_source(error)
            })?;
            pause = LONGEST_PAUSE.min(pause * 2);
        }
        Ok(store)
    }
}

fn not_ready(id: &str, limit: Duration) -> Error {
    let text = format!(
        "The vector store '{id}' did not leave the in-progress state within {limit:?}. The service goes on with it."
    );
    Error::new(ErrorKind::TimedOut, text)
}

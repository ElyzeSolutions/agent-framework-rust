//! Puts the text of one file into the store for search.

use std::time::Duration;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::Error;
use tokio::time::{Instant, timeout, timeout_at};

use super::ContentUnderstandingProvider;
use super::analyze::seconds;
use crate::render::has_body;
use crate::{DocumentEntry, DocumentStatus, FileSearch};

/// A run does not wait longer for the end of a file that nobody needs.
const LONGEST_DELETE: Duration = Duration::from_secs(5);

/// How an upload ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Upload {
    /// A search finds the file.
    Done,
    /// The file has no text that a search could find.
    NoText,
    /// The time is over. A later run goes on.
    Later,
    Failed,
}

impl ContentUnderstandingProvider {
    /// Uploads the text of a file, or goes on with an upload of an earlier run.
    pub(super) async fn upload(
        &self,
        search: &FileSearch,
        key: &str,
        entry: &mut DocumentEntry,
        deadline: Option<Instant>,
    ) -> Upload {
        let text = entry.result.clone().unwrap_or_default();
        if !has_body(&text) {
            entry.status = DocumentStatus::Ready;
            return Upload::NoText;
        }
        entry.status = DocumentStatus::Uploading;
        // A request that has no time to end would only be sent again.
        if deadline.is_some_and(|deadline| deadline <= Instant::now()) {
            return Upload::Later;
        }
        let started = Instant::now();
        let work = self.put(search, key, &text, &mut entry.file_id);
        let ended = match deadline {
            None => Ok(work.await),
            Some(deadline) => timeout_at(deadline, work).await,
        };
        match ended {
            Err(_) => {
                tracing::info!("the upload of a file runs too long, and a later run goes on");
                Upload::Later
            }
            Ok(Ok(())) => {
                entry.status = DocumentStatus::Ready;
                entry.upload_duration_s = Some(seconds(started));
                entry.error = None;
                Upload::Done
            }
            Ok(Err(error)) => {
                tracing::warn!(error = %log_text(&error), "the upload of a file failed");
                entry.status = DocumentStatus::Failed;
                entry.upload_duration_s = Some(seconds(started));
                entry.error = Some(format!("Vector store upload failed: {}", error.message()));
                if let Some(file_id) = entry.file_id.take() {
                    self.remove(search, &file_id).await;
                }
                Upload::Failed
            }
        }
    }

    /// Writes down the id of the file at once, so that a stop does not lose it.
    async fn put(
        &self,
        search: &FileSearch,
        key: &str,
        text: &str,
        file_id: &mut Option<String>,
    ) -> Result<(), Error> {
        let store = &search.vector_store_id;
        let id = if let Some(id) = file_id {
            // Another provider can have started this upload, before a restart.
            self.remember(id);
            id
        } else {
            let name = format!("{key}.md");
            let id = search.backend.upload_file(store, &name, text.as_bytes());
            let id = file_id.insert(id.await?);
            self.remember(id);
            search.backend.attach_file(store, id).await?;
            id
        };
        search.backend.wait_until_indexed(store, id).await
    }

    fn remember(&self, file_id: &str) {
        let mut uploaded = self.uploaded();
        if !uploaded.iter().any(|known| known == file_id) {
            uploaded.push(file_id.to_owned());
        }
    }

    /// Deletes a file that no search finds. When this fails, [`close`](Self::close) tries it again.
    async fn remove(&self, search: &FileSearch, file_id: &str) {
        let deleted = timeout(LONGEST_DELETE, search.backend.delete_file(file_id));
        if matches!(deleted.await, Ok(Ok(()))) {
            self.uploaded().retain(|known| known != file_id);
        }
    }
}

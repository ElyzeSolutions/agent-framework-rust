//! Lets the service read one file.

use std::time::Duration;

use agent_framework_core::types::Error;
use agent_framework_transport::iso_time;
use tokio::time::{Instant, timeout};

use super::ContentUnderstandingProvider;
use crate::document::Pending;
use crate::files::NewFile;
use crate::{AnalysisResult, DocumentEntry, DocumentStatus, ServiceFailure, Source};

/// A later run waits at least so long, because it asks only for a result that is probably ready.
const SHORTEST_LATER_WAIT: Duration = Duration::from_secs(10);

/// A file after the time of the run.
pub(super) struct Analyzed {
    pub key: String,
    pub entry: DocumentEntry,
    /// The analysis, when it still runs.
    pub pending: Option<Pending>,
    /// When the work on the file began.
    pub started: Instant,
}

/// How a wait for an analysis ended.
pub(super) enum Waited {
    Done(AnalysisResult),
    Running,
    Failed(Error),
}

impl ContentUnderstandingProvider {
    pub(super) async fn analyze(&self, file: NewFile, source: Source) -> Analyzed {
        let started = Instant::now();
        let analyzer = file.analyzer.as_deref();
        let analyzer = analyzer.unwrap_or_else(|| self.analyzer_for(&file.media_type));
        let mut entry = DocumentEntry {
            status: DocumentStatus::Analyzing,
            filename: file.key.clone(),
            media_type: file.media_type.clone(),
            analyzer_id: analyzer.to_owned(),
            analyzed_at: None,
            analysis_duration_s: None,
            upload_duration_s: None,
            result: None,
            error: None,
            file_id: None,
            other: serde_json::Map::new(),
        };
        let mut pending = None;
        let started_analysis = self.client.start(analyzer, &source, file.range.as_deref());
        let waited = match started_analysis.await {
            Err(error) => Waited::Failed(error),
            Ok(operation) => {
                let waited = self.wait_for(&operation, self.max_wait).await;
                let analyzer_id = analyzer.to_owned();
                pending = Some(Pending {
                    operation,
                    analyzer_id,
                });
                waited
            }
        };
        if self.finish(&mut entry, waited) {
            pending = None;
            entry.analysis_duration_s = Some(seconds(started));
        }
        Analyzed {
            key: file.key,
            entry,
            pending,
            started,
        }
    }

    /// Waits for an analysis of an earlier run. It answers whether the analysis ended.
    pub(super) async fn resume(&self, entry: &mut DocumentEntry, pending: &Pending) -> bool {
        let limit = self.max_wait.unwrap_or_default().max(SHORTEST_LATER_WAIT);
        let waited = self.wait_for(&pending.operation, Some(limit)).await;
        self.finish(entry, waited)
    }

    async fn wait_for(&self, operation: &crate::Operation, limit: Option<Duration>) -> Waited {
        let result = self.client.wait(operation);
        let result = match limit {
            None => result.await,
            Some(limit) => match timeout(limit, result).await {
                Ok(result) => result,
                Err(_) => return Waited::Running,
            },
        };
        result.map_or_else(Waited::Failed, Waited::Done)
    }

    /// Writes the end of an analysis into the entry. A running one changes nothing.
    fn finish(&self, entry: &mut DocumentEntry, waited: Waited) -> bool {
        match waited {
            Waited::Running => {
                tracing::info!(
                    analyzer = entry.analyzer_id,
                    "the analysis of a file runs on, and a later run gets its result"
                );
                return false;
            }
            Waited::Done(result) => {
                entry.status = DocumentStatus::Ready;
                entry.result = Some(self.render(&result, &entry.filename));
                entry.error = None;
            }
            Waited::Failed(error) => {
                // The log has neither the name of the file nor the words of the service: both are private.
                let failure = error.detail::<ServiceFailure>();
                tracing::warn!(
                    analyzer = entry.analyzer_id,
                    status = failure.and_then(|failure| failure.status).map(|status| status.as_u16()),
                    code = failure.and_then(|failure| failure.code.as_deref()),
                    kind = ?error.kind(),
                    "the analysis of a file failed"
                );
                entry.status = DocumentStatus::Failed;
                entry.error = Some(error.message().to_owned());
            }
        }
        entry.analyzed_at = Some(iso_time(self.clock.wall(), 6));
        true
    }
}

/// The seconds since a moment, with two places.
pub(super) fn seconds(since: Instant) -> f64 {
    (since.elapsed().as_secs_f64() * 100.0).round() / 100.0
}

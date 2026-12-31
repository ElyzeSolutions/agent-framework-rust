//! Lets a model read the files of a person.

mod analyze;
mod run;
mod texts;
mod upload;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{BoxFuture, Clock, ContextProvider, Session, SystemClock, Turn};

use crate::document::State;
use crate::{
    AnalysisResult, ContentUnderstandingClient, DocumentEntry, FileSearch, OutputSections,
    to_llm_input,
};

/// The id of the provider, when the program sets no other one.
pub const DEFAULT_ID: &str = "azure_contentunderstanding";
/// How long a run waits for a file, when the program sets no other time.
pub const DEFAULT_MAX_WAIT: Duration = Duration::from_secs(5);
/// How many files the provider works on at the same time.
const AT_ONCE: usize = 4;

/// Takes the files out of the input of a run and gives the model what Azure Content Understanding read in them.
///
/// It reads documents, images, sound and videos, see [`MediaTypes`](crate::MediaTypes). Other files stay in the input. A message can set
/// the property `filename` of a file, and also `analyzer_id` and `content_range`.
///
/// A run waits only a short time for a file. When the analysis takes longer, the model learns that it runs, and a later run of the
/// session gets the result. A file that fails does not stop the run: the model learns the reason.
///
/// Two files of one session cannot have the same name. The model learns that the second one was not read. After a failure, the same
/// name is free again.
#[derive(Clone)]
pub struct ContentUnderstandingProvider {
    client: ContentUnderstandingClient,
    id: Arc<str>,
    analyzer_id: Option<Arc<str>>,
    max_wait: Option<Duration>,
    output: OutputSections,
    file_search: Option<FileSearch>,
    clock: Arc<dyn Clock>,
    /// The files that this provider put into the store, for all sessions.
    uploaded: Arc<Mutex<Vec<String>>>,
}

impl ContentUnderstandingProvider {
    /// A provider that chooses the analyzer by the type of a file.
    #[must_use]
    pub fn new(client: ContentUnderstandingClient) -> Self {
        Self {
            client,
            id: DEFAULT_ID.into(),
            analyzer_id: None,
            max_wait: Some(DEFAULT_MAX_WAIT),
            output: OutputSections::default(),
            file_search: None,
            clock: Arc::new(SystemClock),
            uploaded: Arc::default(),
        }
    }

    /// Sets the id. Two providers of one agent need two ids.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = id.into();
        self
    }

    /// Uses this analyzer for all files that name no other one, for example `prebuilt-invoice`.
    #[must_use]
    pub fn with_analyzer(mut self, analyzer_id: impl Into<Arc<str>>) -> Self {
        self.analyzer_id = Some(analyzer_id.into());
        self
    }

    /// Sets how long a run waits for the analysis and the upload of a file. `None` waits to the end.
    #[must_use]
    pub fn with_max_wait(mut self, time: impl Into<Option<Duration>>) -> Self {
        self.max_wait = time.into();
        self
    }

    /// Sets what the model gets from a file.
    #[must_use]
    pub fn with_output(mut self, output: OutputSections) -> Self {
        self.output = output;
        self
    }

    /// Puts the texts of the files into a store, and the model searches in it. Without this, the model gets each text whole.
    #[must_use]
    pub fn with_file_search(mut self, search: FileSearch) -> Self {
        self.file_search = Some(search);
        self
    }

    /// Sets the clock for the times in the state of a session.
    #[must_use]
    pub fn with_clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// The analyzer for all files, when the program set one.
    #[must_use]
    pub fn analyzer_id(&self) -> Option<&str> {
        self.analyzer_id.as_deref()
    }

    /// How long a run waits for a file.
    #[must_use]
    pub fn max_wait(&self) -> Option<Duration> {
        self.max_wait
    }

    /// What the model gets from a file.
    #[must_use]
    pub fn output(&self) -> OutputSections {
        self.output
    }

    /// The analyzer for a file of this type.
    #[must_use]
    pub fn analyzer_for(&self, media_type: &str) -> &str {
        if let Some(analyzer) = &self.analyzer_id {
            analyzer
        } else if media_type.starts_with("audio/") {
            "prebuilt-audioSearch"
        } else if media_type.starts_with("video/") {
            "prebuilt-videoSearch"
        } else {
            "prebuilt-documentSearch"
        }
    }

    /// The text that the model gets for a result.
    #[must_use]
    pub fn render(&self, result: &AnalysisResult, filename: &str) -> String {
        let source = ("source".to_owned(), filename.into());
        to_llm_input(result, self.output, &JsonMap::from_iter([source]))
    }

    /// The files of a session by their names.
    ///
    /// # Errors
    ///
    /// The state of the session has another form.
    pub fn documents(&self, session: &Session) -> Result<BTreeMap<String, DocumentEntry>> {
        Ok(self.state(session)?.documents)
    }

    /// Deletes the files that this provider put into the store, for all sessions. The store itself stays. A file that was not deleted
    /// gives a warning in the log, and the next call tries it again.
    pub async fn close(&self) {
        let Some(search) = &self.file_search else {
            return;
        };
        let files = self.uploaded().clone();
        for file_id in files {
            if search.backend.delete_file(&file_id).await.is_ok() {
                self.uploaded().retain(|known| *known != file_id);
            } else {
                tracing::warn!(file_id, "a file in the store was not deleted");
            }
        }
    }

    fn state(&self, session: &Session) -> Result<State> {
        Ok(session.get(&self.id)?.unwrap_or_default())
    }

    fn uploaded(&self) -> MutexGuard<'_, Vec<String>> {
        self.uploaded.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ContextProvider for ContentUnderstandingProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            mark_feature_used(features::AZURE_CONTENTUNDERSTANDING);
            self.prepare(turn).await
        })
    }
}

impl fmt::Debug for ContentUnderstandingProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContentUnderstandingProvider")
            .field("id", &self.id)
            .field("client", &self.client)
            .field("analyzer_id", &self.analyzer_id)
            .field("max_wait", &self.max_wait)
            .field("file_search", &self.file_search)
            .finish_non_exhaustive()
    }
}

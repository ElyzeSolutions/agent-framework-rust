//! Files that nobody can find again when something fails.

use agent_framework_core::telemetry::log_text;
use std::time::Duration;

use crate::project::FoundryProject;

/// The longest time for the files of a call that nobody waits for any more.
const LIMIT: Duration = Duration::from_mins(1);

/// The files of a store that does not exist yet. When there will be no store, they go away again.
pub(super) struct Uploaded {
    project: FoundryProject,
    ids: Vec<String>,
}

impl Uploaded {
    pub(super) fn new(project: &FoundryProject) -> Self {
        let project = project.clone();
        let ids = Vec::new();
        Self { project, ids }
    }

    pub(super) fn add(&mut self, id: String) {
        self.ids.push(id);
    }

    pub(super) fn ids(&self) -> &[String] {
        &self.ids
    }

    /// The files belong to a store now.
    pub(super) fn keep(mut self) {
        self.ids.clear();
    }

    /// Deletes the files. A failure must not hide the one before it, so it is only in the log.
    pub(super) async fn delete(mut self) {
        delete(&self.project, &mut self.ids).await;
    }
}

/// Somebody stopped the call. Then nobody waits for this work.
impl Drop for Uploaded {
    fn drop(&mut self) {
        if self.ids.is_empty() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (project, mut ids) = (self.project.clone(), std::mem::take(&mut self.ids));
        drop(runtime.spawn(async move {
            let _ = tokio::time::timeout(LIMIT, delete(&project, &mut ids)).await;
        }));
    }
}

/// An id goes away after its request, so a stop in the middle still finds it.
async fn delete(project: &FoundryProject, ids: &mut Vec<String>) {
    while let Some(id) = ids.last() {
        if let Err(error) = project.delete_file(id).await {
            tracing::warn!(file = id, error = %log_text(&error), "a file without a vector store was not deleted");
        }
        ids.pop();
    }
}

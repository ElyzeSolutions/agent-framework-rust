//! Puts the texts of files into a store, so that the model can search in them.

mod openai;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Tool};
use agent_framework_transport::Transport;

pub use openai::OpenAiFiles;

/// Puts files into a store for search and deletes them. The program makes the store itself.
pub trait FileSearchBackend: Send + Sync {
    /// Uploads a file. The answer is the id of the file, which the provider writes down at once.
    ///
    /// A backend that needs a second request for the store makes it in [`attach_file`](Self::attach_file). Else a stop between the two
    /// loses the id. When this takes too long, the provider drops the future and calls it again in a later run.
    fn upload_file<'a>(
        &'a self,
        vector_store_id: &'a str,
        filename: &'a str,
        content: &'a [u8],
    ) -> BoxFuture<'a, Result<String>>;

    /// Adds an uploaded file to the store. Without your own one, nothing happens: the upload did it already.
    ///
    /// When this takes too long, a later run goes on with [`wait_until_indexed`](Self::wait_until_indexed). Only the store knows
    /// whether it has the file, so that function must add it when it is not there.
    fn attach_file<'a>(
        &'a self,
        vector_store_id: &'a str,
        file_id: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        let _ = (vector_store_id, file_id);
        Box::pin(std::future::ready(Ok(())))
    }

    /// Waits until a search finds the file. When this takes too long, the provider calls it again in a later run, and does not upload
    /// the file again.
    fn wait_until_indexed<'a>(
        &'a self,
        vector_store_id: &'a str,
        file_id: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        let _ = (vector_store_id, file_id);
        Box::pin(std::future::ready(Ok(())))
    }

    /// Deletes a file. A file that is gone already is no error.
    fn delete_file<'a>(&'a self, file_id: &'a str) -> BoxFuture<'a, Result<()>>;
}

/// Puts the text of each file into a store, and gives the model the tool that searches in it. So a long document does not fill the
/// context.
///
/// Everybody who can search in the store sees all files in it. A session does not separate them, so use a store for one person or for
/// one group.
#[derive(Clone)]
pub struct FileSearch {
    /// Puts the files into the store.
    pub backend: Arc<dyn FileSearchBackend>,
    /// The store.
    pub vector_store_id: String,
    /// The tool that searches in the store, for example the file search of the Responses API.
    pub tool: Tool,
}

impl FileSearch {
    /// Uses a backend of your program.
    pub fn new(
        backend: impl FileSearchBackend + 'static,
        vector_store_id: impl Into<String>,
        tool: impl Into<Tool>,
    ) -> Self {
        Self {
            backend: Arc::new(backend),
            vector_store_id: vector_store_id.into(),
            tool: tool.into(),
        }
    }

    /// Uses a store of `OpenAI`. The address of the transport ends with `/v1`.
    pub fn openai(
        transport: impl Transport + 'static,
        vector_store_id: impl Into<String>,
        tool: impl Into<Tool>,
    ) -> Self {
        Self::new(OpenAiFiles::openai(transport), vector_store_id, tool)
    }

    /// Uses a store of Microsoft Foundry. The address of the transport is the one for the API of `OpenAI`.
    pub fn foundry(
        transport: impl Transport + 'static,
        vector_store_id: impl Into<String>,
        tool: impl Into<Tool>,
    ) -> Self {
        Self::new(OpenAiFiles::foundry(transport), vector_store_id, tool)
    }
}

impl fmt::Debug for FileSearch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileSearch")
            .field("vector_store_id", &self.vector_store_id)
            .field("tool", &self.tool)
            .finish_non_exhaustive()
    }
}

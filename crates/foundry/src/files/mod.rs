//! The files and the vector stores of a project.
//!
//! Give a file to a project with [`FoundryProject::upload_file`], and name it in a tool:
//! [`CodeInterpreter`](crate::tools::CodeInterpreter) reads files, and [`FileSearch`](crate::tools::FileSearch) searches in the stores
//! that [`FoundryProject::create_vector_store`] makes.
//!
//! Everybody who can use the project can use its files. They stay in the project until somebody deletes them.

mod store;
mod uploaded;

use std::path::Path;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{Form, encoded};
use http::header::ACCEPT;
use http::{HeaderValue, Method};
use serde::Deserialize;
use serde_json::Value;

pub use store::{FileCounts, VectorStore, VectorStoreOptions, VectorStoreStatus};

use crate::chat::FOLDER;
use crate::project::{FoundryProject, exchange, wrong};

/// What a file is for. The service checks its content by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum FilePurpose {
    /// A tool reads it: the code interpreter or the file search.
    #[default]
    Assistants,
    /// The model reads it as an input.
    UserData,
    /// The model sees it as an image.
    Vision,
    /// It has the requests of a batch.
    Batch,
    /// It has examples to train a model.
    FineTune,
    /// It has the data of an evaluation.
    Evals,
}

impl FilePurpose {
    /// The word of the service.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Assistants => "assistants",
            Self::UserData => "user_data",
            Self::Vision => "vision",
            Self::Batch => "batch",
            Self::FineTune => "fine-tune",
            Self::Evals => "evals",
        }
    }
}

/// A file that a project keeps.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct StoredFile {
    /// The id. A tool names the file with it.
    pub id: String,
    /// The name that the file had when it was uploaded.
    #[serde(default)]
    pub filename: Option<String>,
    /// The size.
    #[serde(default)]
    pub bytes: Option<u64>,
}

impl FoundryProject {
    /// Uploads a file of this machine. The whole file is in memory during the upload.
    ///
    /// # Errors
    ///
    /// The file cannot be read, the project does not answer, or it refuses the file. For a file that cannot be read,
    /// [`Error::downcast_ref`] finds the [`std::io::Error`].
    pub async fn upload_file(
        &self,
        path: impl AsRef<Path>,
        purpose: FilePurpose,
    ) -> Result<StoredFile> {
        let path = path.as_ref();
        let content = tokio::fs::read(path).await.map_err(|error| {
            let text = format!("The file '{}' cannot be read: {error}", path.display());
            wrong(text).with_source(error)
        })?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.upload_bytes(&name, &content, purpose).await
    }

    /// Uploads a file that is in memory. The service knows the kind of the file by the end of its name, for example `.pdf`.
    ///
    /// # Errors
    ///
    /// The name is empty, the project does not answer, or it refuses the file.
    pub async fn upload_bytes(
        &self,
        name: &str,
        content: &[u8],
        purpose: FilePurpose,
    ) -> Result<StoredFile> {
        if name.trim().is_empty() {
            return Err(wrong("A file needs a name."));
        }
        let mut form = Form::new();
        form.text("purpose", purpose.as_str());
        form.file("file", name, None, content);
        let request = form.into_request(format!("{FOLDER}files"));
        let mut request = request.map_err(Error::other)?;
        let json = HeaderValue::from_static("application/json");
        request.headers.insert(ACCEPT, json);
        mark_feature_used(features::FOUNDRY_CHAT_CLIENT);
        read(exchange(&*self.transport(), request).await?, "a file")
    }

    /// Deletes a file of the project.
    ///
    /// # Errors
    ///
    /// No file can have this id, the project does not answer, or it has no such file.
    pub async fn delete_file(&self, id: &str) -> Result<()> {
        self.delete("files", id, &[]).await
    }

    /// Deletes one thing of this part of the project.
    async fn delete(
        &self,
        part: &str,
        id: &str,
        headers: &[(&'static str, &'static str)],
    ) -> Result<()> {
        let path = format!("{FOLDER}{part}/{}", in_path(id)?);
        mark_feature_used(features::FOUNDRY_CHAT_CLIENT);
        let answer = self.call(Method::DELETE, &path, None, headers).await?;
        if answer.get("deleted") == Some(&Value::Bool(false)) {
            let text = format!("The Foundry project did not delete '{id}'.");
            return Err(Error::new(ErrorKind::Integration, text));
        }
        Ok(())
    }
}

/// An id as one part of a path. A name of dots alone would lead to another address.
fn in_path(id: &str) -> Result<String> {
    if id.trim().trim_matches('.').is_empty() {
        return Err(wrong("The id of a file or of a vector store is missing."));
    }
    Ok(encoded(id))
}

/// Reads what the project says about something that it keeps.
fn read<T: for<'a> Deserialize<'a>>(json: Value, what: &str) -> Result<T> {
    let wrong = || {
        let text = format!("The Foundry project described {what} in a form that is not known.");
        Error::new(ErrorKind::IntegrationInvalidResponse, text)
    };
    // Nobody can use or delete a thing without an id.
    if json
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err(wrong());
    }
    serde_json::from_value(json).map_err(|error| wrong().with_source(error))
}

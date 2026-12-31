//! Files that the provider keeps, for example for its code interpreter or for a request with a large document.

mod download;
mod layers;
mod options;
mod save;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{
    Content, ContentKind, Error, ErrorKind, HostedFile, JsonMap, Raw, Result,
};
use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};

pub use download::FileDownload;
pub use options::FileOptions;

use crate::{FileData, ServiceInfo};

/// Files, one after the other. Nothing is sent before the first read, and a page of the list is read only when it is needed.
pub type FileList = BoxStream<'static, Result<FileInfo>>;

/// What the provider knows about a file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileInfo {
    /// The id at the provider.
    pub id: String,
    /// The name of the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The media type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    /// The size in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// When the file came to the provider: a time with its zone, as in the other answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// What the file is for, in the words of the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    /// The part of the service that keeps the file, for example a container of the code interpreter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// More JSON of the provider.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub additional_properties: JsonMap,
    /// What the provider gave. It is not in JSON.
    #[serde(skip)]
    pub raw: Raw,
}

/// The property of a content with the part of the service that keeps the file.
const SCOPE: &str = "scope";

impl FileInfo {
    /// A file about which only the id is known.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }

    /// The file as a part of a message. The scope is an additional property, and [`FileClientExt::download_content`] reads it again.
    #[must_use]
    pub fn to_content(&self) -> Content {
        let mut content = Content::from(HostedFile {
            file_id: self.id.clone(),
            media_type: self.media_type.clone(),
            name: self.name.clone(),
        });
        if let Some(scope) = &self.scope {
            let properties = &mut content.additional_properties;
            properties.insert(SCOPE.to_owned(), scope.clone().into());
        }
        content
    }
}

/// Keeps files at the provider.
///
/// Drop a future or a list to stop its request.
pub trait FileClient: Send + Sync {
    /// The service behind this client.
    fn info(&self) -> &ServiceInfo;

    /// Gives a file to the provider.
    fn upload(&self, file: FileData, options: FileOptions) -> BoxFuture<'_, Result<FileInfo>>;

    /// Gets a file. The answer is there as soon as the first bytes come.
    fn download<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<FileDownload>>;

    /// What the provider knows about a file. Nothing, when it does not have the file.
    fn find<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<Option<FileInfo>>>;

    /// The files that the provider has.
    fn list(&self, options: FileOptions) -> FileList;

    /// Deletes a file. `false`, when the provider does not have it.
    fn delete<'a>(&'a self, id: &'a str, options: FileOptions) -> BoxFuture<'a, Result<bool>>;
}

#[deny(clippy::missing_trait_methods)]
impl<T: FileClient + ?Sized> FileClient for Arc<T> {
    fn info(&self) -> &ServiceInfo {
        (**self).info()
    }

    fn upload(&self, file: FileData, options: FileOptions) -> BoxFuture<'_, Result<FileInfo>> {
        (**self).upload(file, options)
    }

    fn download<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<FileDownload>> {
        (**self).download(id, options)
    }

    fn find<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<Option<FileInfo>>> {
        (**self).find(id, options)
    }

    fn list(&self, options: FileOptions) -> FileList {
        (**self).list(options)
    }

    fn delete<'a>(&'a self, id: &'a str, options: FileOptions) -> BoxFuture<'a, Result<bool>> {
        (**self).delete(id, options)
    }
}

/// Short ways for the usual work with files.
pub trait FileClientExt: FileClient {
    /// Gives a file of this computer to the provider.
    fn upload_path<'a>(
        &'a self,
        path: &'a Path,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<FileInfo>> {
        Box::pin(async move { self.upload(FileData::read(path).await?, options).await })
    }

    /// Gets the file of a `hosted_file` content. The scope of the options wins over the one of the content.
    fn download_content<'a>(
        &'a self,
        content: &'a Content,
        mut options: FileOptions,
    ) -> BoxFuture<'a, Result<FileDownload>> {
        Box::pin(async move {
            let ContentKind::HostedFile(file) = &content.kind else {
                let kind = content.type_name();
                let text = format!("Expected a file of the provider, not '{kind}'.");
                return Err(Error::new(ErrorKind::InvalidValue, text));
            };
            if options.scope.is_none() {
                options.scope = scope_of(content).map(str::to_owned);
            }
            check_id(&file.file_id)?;
            self.download(&file.file_id, options).await
        })
    }

    /// Reads a file of the provider into memory. A file that is longer than `limit` bytes is an error.
    fn download_data<'a>(
        &'a self,
        id: &'a str,
        limit: usize,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<FileData>> {
        Box::pin(async move {
            check_id(id)?;
            self.download(id, options).await?.read(limit).await
        })
    }

    /// Writes a file of the provider to this computer and returns its path.
    ///
    /// When `path` is empty or a folder, the file gets the name that the provider gives, without the folders in it. A file that is there
    /// already is never changed: that is an error. A download that breaks, or that is dropped, leaves no file.
    fn download_to<'a>(
        &'a self,
        id: &'a str,
        path: &'a Path,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<PathBuf>> {
        Box::pin(async move {
            check_id(id)?;
            self.download(id, options).await?.save(id, path).await
        })
    }
}

impl<T: FileClient + ?Sized> FileClientExt for T {}

/// The code interpreter names its container.
fn scope_of(content: &Content) -> Option<&str> {
    let properties = &content.additional_properties;
    let named = |name| properties.get(name)?.as_str();
    named(SCOPE).or_else(|| named("container_id"))
}

/// Refuses an id without a visible letter. Such an id would mean the list of all files.
///
/// # Errors
///
/// The id has no visible letter.
pub fn check_id(id: &str) -> Result<()> {
    if id.trim().is_empty() {
        let text = "The id of a file cannot be empty.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(())
}

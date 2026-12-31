//! Vector stores: the provider cuts files into pieces, and its search tool finds them.
//!
//! The usual way is: give files to the provider with a [`FileClient`](crate::files::FileClient), make a store with them, wait until the
//! store is ready, and name the store in the search tool of a request.

mod layers;
mod options;
mod wait;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Content, JsonMap, Raw, Result};
use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};

pub use options::{NewVectorStore, StoreFile, StoreOptions};

use crate::ServiceInfo;

/// Vector stores, one after the other. A page is read only when it is needed.
pub type StoreList = BoxStream<'static, Result<VectorStoreInfo>>;

/// The files of a store, one after the other. A page is read only when it is needed.
pub type StoreFileList = BoxStream<'static, Result<StoredFile>>;

/// How many files of a store are ready.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileCounts {
    /// The provider still works on them.
    pub in_progress: u64,
    /// The search finds them.
    pub completed: u64,
    /// The provider cannot use them.
    pub failed: u64,
    /// Somebody stopped the work on them.
    pub cancelled: u64,
    /// All of them.
    pub total: u64,
}

/// What the provider knows about a store.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VectorStoreInfo {
    /// The id at the provider.
    pub id: String,
    /// The name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How many files are ready.
    pub files: FileCounts,
    /// The store is deleted or was not used for too long.
    pub is_expired: bool,
    /// The size in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// When the store was made: a time with its zone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// More JSON of the provider.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub additional_properties: JsonMap,
    /// What the provider gave. It is not in JSON.
    #[serde(skip)]
    pub raw: Raw,
}

impl VectorStoreInfo {
    /// The provider works on no file. Look at [`FileCounts::failed`] too.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.is_expired && self.files.in_progress == 0
    }

    /// The store for the search tool of a request.
    #[must_use]
    pub fn to_content(&self) -> Content {
        Content::hosted_vector_store(&self.id)
    }
}

/// How far the provider is with a file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StoredFileStatus {
    /// It still works on the file.
    #[default]
    InProgress,
    /// The search finds the file.
    Completed,
    /// It cannot use the file.
    Failed,
    /// Somebody stopped the work.
    Cancelled,
}

/// A file in a store.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredFile {
    /// The id of the file at the provider.
    pub id: String,
    /// How far the provider is with the file.
    pub status: StoredFileStatus,
    /// Why the provider cannot use the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Values that a search can filter by.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub attributes: JsonMap,
    /// What the provider gave. It is not in JSON.
    #[serde(skip)]
    pub raw: Raw,
}

/// Keeps vector stores at the provider.
///
/// Drop a future or a list to stop its request.
pub trait VectorStoreClient: Send + Sync {
    /// The service behind this client.
    fn info(&self) -> &ServiceInfo;

    /// Makes a store. The provider can still work on its files when the answer is there.
    fn create(
        &self,
        store: NewVectorStore,
        options: StoreOptions,
    ) -> BoxFuture<'_, Result<VectorStoreInfo>>;

    /// What the provider knows about a store. Nothing, when it does not have the store.
    fn find<'a>(
        &'a self,
        id: &'a str,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<Option<VectorStoreInfo>>>;

    /// The stores that the provider has.
    fn list(&self, options: StoreOptions) -> StoreList;

    /// Deletes a store, but not its files. `false`, when the provider does not have it.
    fn delete<'a>(&'a self, id: &'a str, options: StoreOptions) -> BoxFuture<'a, Result<bool>>;

    /// Puts a file of the provider into a store.
    fn add_file<'a>(
        &'a self,
        id: &'a str,
        file: StoreFile,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<StoredFile>>;

    /// The files of a store.
    fn files(&self, id: &str, options: StoreOptions) -> StoreFileList;

    /// Takes a file out of a store. The provider keeps the file itself. `false`, when the file is not in the store.
    fn remove_file<'a>(
        &'a self,
        id: &'a str,
        file_id: &'a str,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<bool>>;
}

/// Short ways for the usual work with stores.
pub trait VectorStoreClientExt: VectorStoreClient {
    /// Waits until the provider works on no file of the store, and asks again after each `pause`.
    ///
    /// There is no time limit: put one around the future. An error comes when the store is gone. A file that the provider cannot use is
    /// not an error: look at [`FileCounts::failed`].
    fn wait_until_ready<'a>(
        &'a self,
        id: &'a str,
        pause: Duration,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<VectorStoreInfo>> {
        Box::pin(wait::until_ready(self, id, pause, options))
    }
}

impl<T: VectorStoreClient + ?Sized> VectorStoreClientExt for T {}

#[deny(clippy::missing_trait_methods)]
impl<T: VectorStoreClient + ?Sized> VectorStoreClient for Arc<T> {
    fn info(&self) -> &ServiceInfo {
        (**self).info()
    }

    fn create(
        &self,
        store: NewVectorStore,
        options: StoreOptions,
    ) -> BoxFuture<'_, Result<VectorStoreInfo>> {
        (**self).create(store, options)
    }

    fn find<'a>(
        &'a self,
        id: &'a str,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<Option<VectorStoreInfo>>> {
        (**self).find(id, options)
    }

    fn list(&self, options: StoreOptions) -> StoreList {
        (**self).list(options)
    }

    fn delete<'a>(&'a self, id: &'a str, options: StoreOptions) -> BoxFuture<'a, Result<bool>> {
        (**self).delete(id, options)
    }

    fn add_file<'a>(
        &'a self,
        id: &'a str,
        file: StoreFile,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<StoredFile>> {
        (**self).add_file(id, file, options)
    }

    fn files(&self, id: &str, options: StoreOptions) -> StoreFileList {
        (**self).files(id, options)
    }

    fn remove_file<'a>(
        &'a self,
        id: &'a str,
        file_id: &'a str,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<bool>> {
        (**self).remove_file(id, file_id, options)
    }
}

//! The layers around a client for vector stores.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;

use super::{
    NewVectorStore, StoreFile, StoreFileList, StoreList, StoreOptions, StoredFile,
    VectorStoreClient, VectorStoreInfo,
};
use crate::{Layers, ServiceInfo};

impl Layers<dyn VectorStoreClient> {
    /// Starts with the client that does the work.
    pub fn new(client: impl VectorStoreClient + 'static) -> Self {
        Self::around(Arc::new(client))
    }

    /// Changes the options of each request.
    pub fn configure(self, change: impl Fn(&mut StoreOptions) + Send + Sync + 'static) -> Self {
        self.layer(move |next| Arc::new(Configured { next, change }))
    }
}

struct Configured<F> {
    next: Arc<dyn VectorStoreClient>,
    change: F,
}

impl<F: Fn(&mut StoreOptions)> Configured<F> {
    fn changed(&self, mut options: StoreOptions) -> StoreOptions {
        (self.change)(&mut options);
        options
    }
}

impl<F: Fn(&mut StoreOptions) + Send + Sync> VectorStoreClient for Configured<F> {
    fn info(&self) -> &ServiceInfo {
        self.next.info()
    }

    fn create(
        &self,
        store: NewVectorStore,
        options: StoreOptions,
    ) -> BoxFuture<'_, Result<VectorStoreInfo>> {
        self.next.create(store, self.changed(options))
    }

    fn find<'a>(
        &'a self,
        id: &'a str,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<Option<VectorStoreInfo>>> {
        self.next.find(id, self.changed(options))
    }

    fn list(&self, options: StoreOptions) -> StoreList {
        self.next.list(self.changed(options))
    }

    fn delete<'a>(&'a self, id: &'a str, options: StoreOptions) -> BoxFuture<'a, Result<bool>> {
        self.next.delete(id, self.changed(options))
    }

    fn add_file<'a>(
        &'a self,
        id: &'a str,
        file: StoreFile,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<StoredFile>> {
        self.next.add_file(id, file, self.changed(options))
    }

    fn files(&self, id: &str, options: StoreOptions) -> StoreFileList {
        self.next.files(id, self.changed(options))
    }

    fn remove_file<'a>(
        &'a self,
        id: &'a str,
        file_id: &'a str,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<bool>> {
        self.next.remove_file(id, file_id, self.changed(options))
    }
}

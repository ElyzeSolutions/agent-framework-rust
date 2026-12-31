//! What the collections of one store share: the database, and which containers went away.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::Result;
use tokio::sync::OnceCell;

use super::failed;
use crate::{Container, CosmosClient, CosmosErrorKind};

/// One database, for a store and all its collections.
pub(super) struct Database {
    pub(super) client: Arc<dyn CosmosClient>,
    pub(super) name: String,
    pub(super) is_created: bool,
    /// Set when the database is there. A failure is not kept.
    ready: OnceCell<()>,
    /// How often each container was deleted. A collection that checked its container before must check the new one.
    deletions: Mutex<HashMap<String, u64>>,
}

impl fmt::Debug for Database {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Database")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Database {
    pub(super) fn new(client: Arc<dyn CosmosClient>, name: String, is_created: bool) -> Self {
        Self {
            client,
            name,
            is_created,
            ready: OnceCell::new(),
            deletions: Mutex::default(),
        }
    }

    /// Sees one time that the database is there, or creates it when the program wants that.
    pub(super) async fn open(&self) -> Result<()> {
        let open = || async {
            if self.is_created {
                self.client.create_database(&self.name).await
            } else {
                self.client.check_database(&self.name).await
            }
        };
        self.ready
            .get_or_try_init(open)
            .await
            .map(drop)
            .map_err(failed)
    }

    /// The container with this name. It sends nothing.
    pub(super) fn container(&self, name: &str) -> Result<Arc<dyn Container>> {
        self.client.container(&self.name, name).map_err(failed)
    }

    pub(super) async fn exists(&self, name: &str) -> Result<bool> {
        self.open().await?;
        match self.container(name)?.check().await {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == CosmosErrorKind::NotFound => Ok(false),
            Err(error) => Err(failed(error)),
        }
    }

    pub(super) async fn delete(&self, name: &str) -> Result<()> {
        self.open().await?;
        let answer = self.client.delete_container(&self.name, name).await;
        // Also after an error: nobody knows if the container is still there.
        let mut deletions = self
            .deletions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *deletions.entry(name.to_owned()).or_default() += 1;
        match answer {
            Err(error) if error.kind() != CosmosErrorKind::NotFound => Err(failed(error)),
            _ => Ok(()),
        }
    }

    pub(super) fn deletions(&self, name: &str) -> u64 {
        let deletions = self
            .deletions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        deletions.get(name).copied().unwrap_or_default()
    }
}

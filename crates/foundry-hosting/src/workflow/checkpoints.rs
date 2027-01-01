//! Checkpoints of workflows in the state store of the service.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_workflows::{CheckpointStorage, WorkflowCheckpoint};
use serde_json::Value;

use crate::config::wrong;
use crate::hash::sha256;
use crate::sessions::store_name;
use crate::store::{StateStore, StateStores, WriteRule};
use crate::{CallId, RequestContext, RequestScope};

const ROOT: &str = "checkpoints";

/// Gives the checkpoints of one conversation with a workflow.
///
/// A host asks for each request, because the rights of the request go to the service with each call. A store of your own must keep the
/// checkpoints of two scopes and of two contexts apart.
pub trait CheckpointStores: Send + Sync {
    /// The checkpoints of this scope and this context.
    ///
    /// # Errors
    ///
    /// The id of the context is empty.
    fn for_request(
        &self,
        scope: Option<&RequestScope>,
        context_id: &str,
        context: &RequestContext,
    ) -> Result<Arc<dyn CheckpointStorage>>;
}

/// Gives a [`FoundryCheckpointStore`] for each conversation.
#[derive(Clone)]
pub struct FoundryCheckpoints(Arc<dyn StateStores>);

impl FoundryCheckpoints {
    /// Keeps checkpoints in these stores.
    #[must_use]
    pub const fn new(stores: Arc<dyn StateStores>) -> Self {
        Self(stores)
    }
}

impl fmt::Debug for FoundryCheckpoints {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FoundryCheckpoints")
    }
}

impl CheckpointStores for FoundryCheckpoints {
    fn for_request(
        &self,
        scope: Option<&RequestScope>,
        context_id: &str,
        context: &RequestContext,
    ) -> Result<Arc<dyn CheckpointStorage>> {
        let stores = Arc::clone(&self.0);
        let store =
            FoundryCheckpointStore::new(stores, scope, context_id, context.call_id.clone())?;
        Ok(Arc::new(store))
    }
}

/// The checkpoints of one conversation. They are plain JSON, so reading one runs no code.
pub struct FoundryCheckpointStore {
    stores: Arc<dyn StateStores>,
    name: String,
    call: Option<CallId>,
}

impl fmt::Debug for FoundryCheckpointStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FoundryCheckpointStore")
    }
}

impl FoundryCheckpointStore {
    /// The checkpoints of this context. `call` is the call of the request.
    ///
    /// # Errors
    ///
    /// The id of the context is empty.
    pub fn new(
        stores: Arc<dyn StateStores>,
        scope: Option<&RequestScope>,
        context_id: &str,
        call: Option<CallId>,
    ) -> Result<Self> {
        if context_id.is_empty() {
            return Err(wrong(
                "context_id must be provided to initialize a FoundryCheckpointStore.",
            ));
        }
        Ok(Self {
            stores,
            name: store_name(ROOT, scope, Some(context_id)),
            call,
        })
    }

    async fn open(&self) -> Result<Arc<dyn StateStore>> {
        Ok(self.stores.open(&self.name, self.call.as_ref()).await?)
    }

    async fn read(&self, store: &dyn StateStore, id: &str) -> Result<Option<WorkflowCheckpoint>> {
        let item = store.get(id, self.call.as_ref()).await?;
        // The text of a parser can have a part of the conversation, so it goes nowhere.
        let read = |item: crate::StateItem| serde_json::from_value(Value::Object(item.value));
        let checkpoint = item.map(read).transpose();
        checkpoint.map_err(|_| damaged("A stored checkpoint has not the expected form."))
    }
}

pub(super) fn damaged(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::WorkflowCheckpoint, text)
}

impl CheckpointStorage for FoundryCheckpointStore {
    fn save<'a>(&'a self, checkpoint: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let Value::Object(value) = serde_json::to_value(checkpoint)? else {
                return Err(damaged("A checkpoint has no JSON object as its form."));
            };
            let (id, call) = (&checkpoint.checkpoint_id, self.call.as_ref());
            let store = self.open().await?;
            store.put(id, value, WriteRule::Always, call).await?;
            Ok(id.clone())
        })
    }

    fn load<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<WorkflowCheckpoint>> {
        Box::pin(async move {
            let store = self.open().await?;
            let found = self.read(&*store, checkpoint_id).await?;
            found.ok_or_else(|| damaged(format!("No checkpoint found with ID {checkpoint_id}")))
        })
    }

    fn list<'a>(
        &'a self,
        workflow_name: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorkflowCheckpoint>>> {
        Box::pin(async move {
            let store = self.open().await?;
            let mut all = Vec::new();
            let mut after: Option<String> = None;
            let mut followed = HashSet::new();
            loop {
                let page = store.keys(after.as_deref(), self.call.as_ref()).await?;
                for key in &page.keys {
                    // Another request can delete one in between.
                    let checkpoint = self.read(&*store, key).await?;
                    all.extend(checkpoint.filter(|one| one.workflow_name == workflow_name));
                }
                // A page that came before would bring the same pages forever.
                let next = page.next.filter(|next| followed.insert(next.clone()));
                if next.is_none() {
                    return Ok(all);
                }
                after = next;
            }
        })
    }

    fn delete<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let store = self.open().await?;
            let deleted = store.delete(checkpoint_id, None, self.call.as_ref()).await;
            Ok(deleted?)
        })
    }
}

/// The fingerprint of a loaded checkpoint. The order of the keys does not matter.
pub(super) fn fingerprint(checkpoint: &WorkflowCheckpoint) -> Result<String> {
    let mut value = serde_json::to_value(checkpoint)?;
    value.sort_all_objects();
    Ok(sha256(&serde_json::to_vec(&value)?))
}

//! Checkpoints that know to whom they belong.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_workflows::{CheckpointStorage, WorkflowCheckpoint};
use serde_json::{Value, json};

/// The place in the facts of a checkpoint. The Python version uses the same one.
const OWNER: &str = "ag_ui_workflow_request_owner";

/// Who asks for a checkpoint: the scope of the person, and the thread that the client named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Asker {
    pub(super) scope: Option<String>,
    pub(super) thread_id: Option<String>,
}

impl Asker {
    /// No scope and no thread: a program with one user, and a client that keeps no ids.
    pub(super) const fn is_nobody(&self) -> bool {
        self.scope.is_none() && self.thread_id.is_none()
    }
}

/// The storage of a workflow for one asker. Checkpoints of others are not there for it.
pub(super) struct OwnedCheckpoints {
    storage: Arc<dyn CheckpointStorage>,
    asker: Asker,
    /// The id of the server for a thread without an id of the client. The client can send it with the next request.
    made_thread_id: Option<String>,
}

impl OwnedCheckpoints {
    pub(super) fn new(storage: Arc<dyn CheckpointStorage>, asker: Asker, thread_id: &str) -> Self {
        let made_thread_id = asker.thread_id.is_none().then(|| thread_id.to_owned());
        Self {
            storage,
            asker,
            made_thread_id,
        }
    }

    /// A checkpoint, when it belongs to the asker. `None` for a checkpoint of somebody else.
    pub(super) async fn find(&self, id: &str) -> Result<Option<WorkflowCheckpoint>> {
        let checkpoint = self.storage.load(id).await?;
        Ok(self.is_own(&checkpoint).then_some(checkpoint))
    }

    fn is_own(&self, checkpoint: &WorkflowCheckpoint) -> bool {
        let Some(owner) = Owner::of(&checkpoint.metadata) else {
            return self.asker.is_nobody();
        };
        if owner.asker == self.asker {
            return true;
        }
        let made = owner.made_thread_id.as_ref();
        owner.asker.thread_id.is_none()
            && owner.asker.scope == self.asker.scope
            && made.is_some_and(|made| self.asker.thread_id.as_ref() == Some(made))
    }
}

struct Owner {
    asker: Asker,
    made_thread_id: Option<String>,
}

impl Owner {
    /// `None` when nobody wrote an owner, or when it cannot be read.
    fn of(metadata: &JsonMap) -> Option<Self> {
        let owner = metadata.get(OWNER)?.as_object()?;
        let text = |name: &str| match owner.get(name) {
            None | Some(Value::Null) => Some(None),
            Some(Value::String(text)) => Some(Some(text.clone())),
            Some(_) => None,
        };
        Some(Self {
            asker: Asker {
                scope: text("snapshot_scope")?,
                thread_id: text("thread_id")?,
            },
            made_thread_id: text("generated_thread_id").flatten(),
        })
    }
}

fn foreign() -> Error {
    Error::new(
        ErrorKind::WorkflowCheckpoint,
        "The workflow checkpoint is unavailable for this AG-UI request owner.",
    )
}

impl CheckpointStorage for OwnedCheckpoints {
    fn save<'a>(&'a self, checkpoint: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>> {
        let mut owner =
            json!({"snapshot_scope": self.asker.scope, "thread_id": self.asker.thread_id});
        if let (Some(id), Some(owner)) = (&self.made_thread_id, owner.as_object_mut()) {
            owner.insert("generated_thread_id".to_owned(), id.as_str().into());
        }
        let mut checkpoint = checkpoint.clone();
        checkpoint.metadata.insert(OWNER.to_owned(), owner);
        Box::pin(async move { self.storage.save(&checkpoint).await })
    }

    fn load<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<WorkflowCheckpoint>> {
        Box::pin(async move { self.find(checkpoint_id).await?.ok_or_else(foreign) })
    }

    fn list<'a>(
        &'a self,
        workflow_name: &'a str,
    ) -> BoxFuture<'a, Result<Vec<WorkflowCheckpoint>>> {
        Box::pin(async move {
            let mut all = self.storage.list(workflow_name).await?;
            all.retain(|checkpoint| self.is_own(checkpoint));
            Ok(all)
        })
    }

    fn delete<'a>(&'a self, checkpoint_id: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            self.load(checkpoint_id).await?;
            self.storage.delete(checkpoint_id).await
        })
    }
}

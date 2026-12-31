//! Makes a collection once.

use agent_framework_types::Result;
use futures_util::lock::Mutex;

use crate::collection::{Collection, Record};

/// Remembers that the collection is there. Runs that come at the same time wait for the first one.
#[derive(Debug, Default)]
pub(super) struct Ready(Mutex<bool>);

impl Ready {
    /// Makes the collection when nobody did it yet. After an error the next call tries again.
    pub(super) async fn ensure<T: Record>(&self, collection: &Collection<T>) -> Result<()> {
        let mut is_ready = self.0.lock().await;
        if !*is_ready {
            collection.ensure_exists().await?;
            *is_ready = true;
        }
        Ok(())
    }
}

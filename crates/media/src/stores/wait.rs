//! Waits until a store is ready.

use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};

use super::{StoreOptions, VectorStoreClient, VectorStoreInfo};

/// A pause of zero would send one request after the other.
const SHORTEST_PAUSE: Duration = Duration::from_millis(50);

pub(super) async fn until_ready(
    client: &(impl VectorStoreClient + ?Sized),
    id: &str,
    pause: Duration,
    options: StoreOptions,
) -> Result<VectorStoreInfo> {
    loop {
        let found = client.find(id, options.clone()).await?;
        let store = found.filter(|store| !store.is_expired);
        let store = store.ok_or_else(|| {
            let text = "The vector store does not exist, or it is expired.";
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        if store.is_ready() {
            return Ok(store);
        }
        let sleep = tokio::time::sleep(pause.max(SHORTEST_PAUSE));
        let sleep = async {
            sleep.await;
            Ok(())
        };
        options.call.stop.guard(sleep).await?;
    }
}

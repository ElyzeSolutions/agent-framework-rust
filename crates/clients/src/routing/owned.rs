//! The clients behind a router.

use std::sync::Arc;

use agent_framework_core::ChatClient;
use agent_framework_core::types::Result;

/// Different clients, each one once.
pub(super) fn different<'a>(
    clients: impl IntoIterator<Item = &'a Arc<dyn ChatClient>>,
) -> Vec<&'a Arc<dyn ChatClient>> {
    let mut all: Vec<&Arc<dyn ChatClient>> = Vec::new();
    for client in clients {
        if !all.iter().any(|known| Arc::ptr_eq(known, client)) {
            all.push(client);
        }
    }
    all
}

/// Closes each client one time, also after one of them failed. The first error counts.
pub(super) async fn close_all<'a>(
    clients: impl IntoIterator<Item = &'a Arc<dyn ChatClient>>,
) -> Result<()> {
    let mut result = Ok(());
    for client in different(clients) {
        let closed = client.close().await;
        result = result.and(closed);
    }
    result
}

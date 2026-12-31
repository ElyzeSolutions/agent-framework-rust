//! What each store must know about the service.

use std::time::Duration;

/// Operations in one batch.
pub(crate) const OPERATIONS: usize = 100;
/// Bytes of one document, with some space for what the service adds.
pub(crate) const DOCUMENT_BYTES: usize = 2 * 1024 * 1024 - 4 * 1024;
/// Bytes of one batch. The service takes 2 MB; the rest is for what is around the documents.
pub(crate) const BATCH_BYTES: usize = 1_900_000;

/// Waits a little longer each time.
pub(crate) async fn pause(tries: u32) {
    let steps = 1 << tries.saturating_sub(1).min(5);
    tokio::time::sleep(Duration::from_millis(50).saturating_mul(steps)).await;
}

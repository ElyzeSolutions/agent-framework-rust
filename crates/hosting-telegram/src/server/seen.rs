//! Remembers updates, because Telegram sends one again when it got no answer.

use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_hosting::{Shelf, ShelfLimits};

/// Knows which updates a bot got already.
///
/// The default is [`RecentUpdates`]. A program with more than one instance needs one place for all of them, for example a table with
/// a unique key.
pub trait SeenUpdates: Send + Sync {
    /// Takes an update. It is true for the first caller and false for each later one, also when two ask at the same time.
    ///
    /// Telegram sends an update again for at most 24 hours. After that an id can go away.
    ///
    /// # Errors
    ///
    /// The store failed. Telegram sends the update again.
    fn claim(&self, bot_id: i64, update_id: i64) -> BoxFuture<'_, Result<bool>>;
}

/// The last updates in the memory of this process: 10 000 for at most 24 hours.
#[derive(Debug)]
pub struct RecentUpdates(Shelf<(i64, i64), ()>);

impl Default for RecentUpdates {
    fn default() -> Self {
        Self(Shelf::new(ShelfLimits {
            entries: 10_000,
            idle: Some(Duration::from_hours(24)),
        }))
    }
}

impl SeenUpdates for RecentUpdates {
    fn claim(&self, bot_id: i64, update_id: i64) -> BoxFuture<'_, Result<bool>> {
        let before = self.0.put((bot_id, update_id), ());
        Box::pin(std::future::ready(Ok(before.is_none())))
    }
}

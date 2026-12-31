//! One after the other.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use tokio::sync::{Mutex as Turn, OwnedMutexGuard};

/// Lets work with the same key wait for each other. Work with other keys goes on at the same time.
#[derive(Debug)]
pub struct Turns<K>(Mutex<HashMap<K, Weak<Turn<()>>>>);

/// The turn of one work. The next one starts when it is dropped.
#[derive(Debug)]
#[must_use = "the turn ends when this value is dropped"]
pub struct TurnGuard(#[expect(dead_code, reason = "it holds the lock")] OwnedMutexGuard<()>);

impl<K> Default for Turns<K> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<K: Clone + Eq + Hash> Turns<K> {
    /// Waits for the turn.
    pub async fn wait(&self, key: &K) -> TurnGuard {
        TurnGuard(self.turn(key).lock_owned().await)
    }

    /// Starts the turn now, or gives nothing when other work has it or waits for it.
    pub fn start_now(&self, key: &K) -> Option<TurnGuard> {
        let turn = self.turn(key);
        turn.try_lock_owned().ok().map(TurnGuard)
    }

    /// Whether work has this key or waits for it. It can change at once, so it is good only for an early answer: the work itself needs
    /// [`start_now`](Self::start_now).
    #[must_use]
    pub fn is_busy(&self, key: &K) -> bool {
        let turns = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        turns.get(key).is_some_and(|turn| turn.strong_count() > 0)
    }

    /// How many keys have work now.
    #[must_use]
    pub fn busy(&self) -> usize {
        let turns = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        turns
            .values()
            .filter(|turn| turn.strong_count() > 0)
            .count()
    }

    fn turn(&self, key: &K) -> Arc<Turn<()>> {
        let mut turns = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(turn) = turns.get(key).and_then(Weak::upgrade) {
            return turn;
        }
        // Only the keys with work stay here. To look at all of them each time would be slow with many.
        if turns.len() == turns.capacity() {
            turns.retain(|_, turn| turn.strong_count() > 0);
        }
        let turn = Arc::default();
        turns.insert(key.clone(), Arc::downgrade(&turn));
        turn
    }
}

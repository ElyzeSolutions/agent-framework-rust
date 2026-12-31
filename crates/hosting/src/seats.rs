//! Places for work that runs at the same time.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::Owner;

/// Limits how much work runs at the same time: for each owner, and for all together. So one busy owner leaves room for the others. A
/// clone has the same places.
#[derive(Debug, Clone)]
pub struct Seats {
    each: usize,
    all: usize,
    taken: Arc<Mutex<Taken>>,
}

#[derive(Debug, Default)]
struct Taken {
    owners: HashMap<Owner, usize>,
    all: usize,
}

/// One place. The drop gives it back.
#[derive(Debug)]
#[must_use = "the drop gives the place back"]
pub struct Seat {
    owner: Owner,
    taken: Arc<Mutex<Taken>>,
}

fn lock(taken: &Mutex<Taken>) -> MutexGuard<'_, Taken> {
    taken.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Seats {
    /// So many places for one owner, and so many for all. The second number counts as at least the first one.
    #[must_use]
    pub fn new(each: usize, all: usize) -> Self {
        Self {
            each,
            all: all.max(each),
            taken: Arc::default(),
        }
    }

    /// Takes a place, when the owner and all together have one left.
    #[must_use]
    pub fn take(&self, owner: &Owner) -> Option<Seat> {
        let mut taken = lock(&self.taken);
        let own = taken.owners.get(owner).copied().unwrap_or_default();
        if own >= self.each || taken.all >= self.all {
            return None;
        }
        taken.owners.insert(owner.clone(), own + 1);
        taken.all += 1;
        Some(Seat {
            owner: owner.clone(),
            taken: Arc::clone(&self.taken),
        })
    }

    /// How many places are taken.
    #[must_use]
    pub fn taken(&self) -> usize {
        lock(&self.taken).all
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut taken = lock(&self.taken);
        taken.all = taken.all.saturating_sub(1);
        let Some(own) = taken.owners.get_mut(&self.owner) else {
            return;
        };
        *own = own.saturating_sub(1);
        if *own == 0 {
            taken.owners.remove(&self.owner);
        }
    }
}

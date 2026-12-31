//! How many bytes all results of one run keep for the program. A run with a hundred calls keeps no more than one large result.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

#[derive(Default)]
struct Kept {
    /// The largest limit of the servers that took part. It is the limit of the run.
    limit: usize,
    used: usize,
}

struct Known {
    /// Holds the address of the run, so that no other run gets the same one while this entry exists.
    run: Weak<str>,
    kept: Arc<Mutex<Kept>>,
}

/// The runs of this process. All servers of a run share one budget, so no server can own it.
#[derive(Default)]
struct Runs {
    known: BTreeMap<usize, Known>,
    /// Ended runs leave when there are this many entries.
    clean_at: usize,
}

static RUNS: Mutex<Runs> = Mutex::new(Runs {
    known: BTreeMap::new(),
    clean_at: 64,
});

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Runs {
    fn kept(&mut self, run: &Arc<str>) -> Arc<Mutex<Kept>> {
        let address = Arc::as_ptr(run).cast::<u8>().addr();
        if let Some(known) = self.known.get(&address) {
            return Arc::clone(&known.kept);
        }
        if self.known.len() >= self.clean_at {
            self.known.retain(|_, known| known.run.strong_count() > 0);
            self.clean_at = self.known.len().saturating_mul(2).max(64);
        }
        let kept = Arc::default();
        let known = Known {
            run: Arc::downgrade(run),
            kept: Arc::clone(&kept),
        };
        self.known.insert(address, known);
        kept
    }
}

/// The budget of one run.
pub(crate) struct Budget(Option<Arc<Mutex<Kept>>>);

impl Budget {
    /// The budget of the run with this id. A call without a run has only the limit of its own result.
    pub(crate) fn of(run: &Arc<str>) -> Self {
        Self((!run.is_empty()).then(|| lock(&RUNS).kept(run)))
    }

    /// How many bytes a value can have now. `None` is no limit.
    pub(super) fn left(&self, limit: Option<usize>) -> Option<usize> {
        let limit = limit?;
        let Some(kept) = &self.0 else {
            return Some(limit);
        };
        let mut kept = lock(kept);
        kept.limit = kept.limit.max(limit);
        Some(limit.min(kept.limit.saturating_sub(kept.used)))
    }

    /// Takes the bytes of a value. It is false when another call of the run was faster and took them.
    pub(super) fn take(&self, bytes: usize, limit: Option<usize>) -> bool {
        let (Some(_), Some(kept)) = (limit, &self.0) else {
            return true;
        };
        let mut kept = lock(kept);
        if bytes > kept.limit.saturating_sub(kept.used) {
            return false;
        }
        kept.used = kept.used.saturating_add(bytes);
        true
    }
}

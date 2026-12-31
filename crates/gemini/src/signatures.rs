//! Remembers the thought signatures of function calls.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// How many signatures a client keeps when nobody chose a number.
pub(crate) const USUAL_LIMIT: usize = 256;

/// The signatures of the last function calls, by the id of the call.
///
/// Gemini 3 signs a function call and wants the signature back with it. The signature travels as reasoning before the call. Some
/// surfaces drop it, for example an approval that goes through a browser. Then the client finds it here.
pub(crate) struct Signatures {
    limit: usize,
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    /// The signature, and the time when it came last.
    by_call: HashMap<Arc<str>, (Arc<str>, u64)>,
    by_time: BTreeMap<u64, Arc<str>>,
    clock: u64,
}

impl Signatures {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            known: Mutex::default(),
        }
    }

    /// Keeps a signature. The oldest one goes when there are too many.
    pub(crate) fn remember(&self, call_id: &str, signature: &str) {
        let call_id: Arc<str> = call_id.into();
        let mut guard = self.lock();
        let known = &mut *guard;
        known.clock += 1;
        let entry = (signature.into(), known.clock);
        if let Some((_, before)) = known.by_call.insert(Arc::clone(&call_id), entry) {
            known.by_time.remove(&before);
        }
        known.by_time.insert(known.clock, call_id);
        while known.by_call.len() > self.limit
            && let Some((_, oldest)) = known.by_time.pop_first()
        {
            known.by_call.remove(&oldest);
        }
    }

    pub(crate) fn recall(&self, call_id: &str) -> Option<Arc<str>> {
        let known = self.lock();
        let (signature, _) = known.by_call.get(call_id)?;
        Some(Arc::clone(signature))
    }

    fn lock(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

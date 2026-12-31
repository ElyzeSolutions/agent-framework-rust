//! What the server remembers about the newest conversations and responses.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The newest entries. When there are too many, the oldest one goes.
#[derive(Debug)]
pub(super) struct Recent<T> {
    rows: Mutex<Rows<T>>,
    most: usize,
}

#[derive(Debug)]
struct Rows<T> {
    all: HashMap<String, T>,
    order: VecDeque<String>,
}

impl<T: Clone> Recent<T> {
    pub(super) fn new(most: usize) -> Self {
        let rows = Rows {
            all: HashMap::new(),
            order: VecDeque::new(),
        };
        Self {
            rows: Mutex::new(rows),
            most,
        }
    }

    fn rows(&self) -> MutexGuard<'_, Rows<T>> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn set(&self, id: &str, value: T) {
        let mut rows = self.rows();
        if rows.all.insert(id.to_owned(), value).is_none() {
            rows.order.push_back(id.to_owned());
        }
        while rows.order.len() > self.most {
            if let Some(old) = rows.order.pop_front() {
                rows.all.remove(&old);
            }
        }
    }

    pub(super) fn get(&self, id: &str) -> Option<T> {
        self.rows().all.get(id).cloned()
    }
}

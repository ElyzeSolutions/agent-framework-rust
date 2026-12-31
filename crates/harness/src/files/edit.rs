//! Changes that lose nothing when the model asks for several at the same time.

use std::io;
use std::sync::Arc;

use unicode_normalization::UnicodeNormalization;

use super::error::FileResult;
use super::store::Place;
use super::{FileStore, path};
use crate::work::{Locks, to_end};

/// Changes in one directory of a place go one after the other, for all providers of the process.
static LOCKS: Locks<(Place, String)> = Locks::new();

/// Changes files while nobody else changes a file in this directory.
///
/// Some file systems treat two spellings as one name, for example `A` and `a`, or `é` as one letter and as two. They share a lock
/// here. On other systems two such directories only wait for each other.
///
/// A change that started always runs to its end, also when somebody drops this future. A write that comes late would else destroy the
/// next change. A change that still waits for the others does not start then.
pub(crate) async fn change<T: Send + 'static>(
    store: &Arc<dyn FileStore>,
    directory: &str,
    change: impl Future<Output = FileResult<T>> + Send + 'static,
) -> FileResult<T> {
    let name: String = directory.nfc().collect::<String>().to_lowercase();
    let key = (Place::of(store), name);
    // The store must live as long as the lock, because its address can be the key.
    let store = Arc::clone(store);
    // Taken here and not in the work, because a task that starts later could else come first.
    let held = LOCKS.hold(key).await;
    let work = async move {
        let result = change.await;
        drop((held, store));
        result
    };
    to_end(work).await.map_err(io::Error::other)?
}

/// The same for the directory of a file.
pub(crate) async fn change_file<T: Send + 'static>(
    store: &Arc<dyn FileStore>,
    path: &str,
    work: impl Future<Output = FileResult<T>> + Send + 'static,
) -> FileResult<T> {
    change(store, path::split(path).0, work).await
}

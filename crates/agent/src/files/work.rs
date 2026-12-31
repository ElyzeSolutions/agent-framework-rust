//! File work away from the async threads, one task at a time for each file.

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::path::{Path, PathBuf};

use agent_framework_core::types::{Error, ErrorKind, Result};
use tokio::sync::Mutex;
use tracing::{Span, dispatcher};

/// Locks for all files of the process. Two files can share one: then one of them waits a little longer.
static LOCKS: [Mutex<()>; 64] = [const { Mutex::const_new(()) }; 64];

/// Works on a file while nobody else in this process does. Tasks for one file run in the order in which they came.
///
/// The lock belongs to the work. So when somebody drops the future, the work ends first, and only then the next task starts.
///
/// # Errors
///
/// The work failed, or it panicked.
pub async fn exclusively<T: Send + 'static>(
    path: PathBuf,
    work: impl FnOnce(&Path) -> Result<T> + Send + 'static,
) -> Result<T> {
    let number = BuildHasherDefault::<DefaultHasher>::default().hash_one(&path) % 64;
    let place = usize::try_from(number).unwrap_or_default();
    #[expect(
        clippy::indexing_slicing,
        reason = "the rest of a division by 64 is always a place in a list of 64"
    )]
    let lock = LOCKS[place].lock().await;
    // The log lines of the work belong to the caller, not to the thread.
    let span = Span::current();
    let logger = dispatcher::get_default(Clone::clone);
    let task = tokio::task::spawn_blocking(move || {
        let _lock = lock;
        dispatcher::with_default(&logger, || span.in_scope(|| work(&path)))
    });
    task.await.map_err(|error| {
        Error::new(ErrorKind::Storage, "The work on a file did not end.").with_source(error)
    })?
}

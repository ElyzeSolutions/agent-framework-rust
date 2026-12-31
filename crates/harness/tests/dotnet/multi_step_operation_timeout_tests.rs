use std::sync::Arc;
use std::time::Duration;

use agent_framework_harness::files::{FileError, FileQuery, SearchLimits};

use crate::stores::{Changed, PlainStore, shared, write};

/// Each step of the search is shorter than the limit. All steps together are longer.
#[tokio::test(start_paused = true)]
async fn run_step_completed_step_does_not_reset_timeout_async() {
    let files = shared(&Arc::new(PlainStore::default()));
    write(&*files, "a.txt", "needle").await;
    let store = Changed::asking(files, |_, _| async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        Ok(())
    });
    let limits = |time| SearchLimits {
        time: Duration::from_secs(time),
        ..SearchLimits::default()
    };
    let query = FileQuery::new("", "needle").with_limits(limits(10));
    let error = store.search(&query).await.unwrap_err();
    assert!(matches!(error, FileError::TimedOut(_)), "{error:?}");
    let query = query.with_limits(limits(13));
    assert_eq!(store.search(&query).await.unwrap().len(), 1);
}

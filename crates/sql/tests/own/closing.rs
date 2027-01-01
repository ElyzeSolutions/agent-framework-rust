//! The end of a store.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_sql::{Database, Row, SqlStore, Statement, Transaction};

use crate::plain::Plain;

/// Counts the closes that came to their end. The first one takes too long.
#[derive(Default)]
struct Slow {
    begun: AtomicUsize,
    ended: AtomicUsize,
}

impl Database for Slow {
    fn query<'a>(&'a self, _: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn begin(&self) -> BoxFuture<'_, Result<Box<dyn Transaction>>> {
        unreachable!("nobody writes")
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            if self.begun.fetch_add(1, Ordering::SeqCst) == 0 {
                std::future::pending::<()>().await;
            }
            self.ended.fetch_add(1, Ordering::SeqCst);
        })
    }
}

#[tokio::test]
async fn a_dropped_close_leaves_no_database_open() {
    let database = Arc::new(Slow::default());
    let store = SqlStore::new(Plain, Arc::clone(&database) as _);
    let close = tokio::time::timeout(Duration::from_millis(1), store.close());
    close.await.unwrap_err();
    store.close().await;
    store.close().await;
    assert_eq!(database.ended.load(Ordering::SeqCst), 1);
}

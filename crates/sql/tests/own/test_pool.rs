use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_sql::{Connector, Pool};
use agent_framework_types::{Error, ErrorKind, Result};
use futures_util::FutureExt;
use tokio::time::timeout;

/// Counts the open connections.
#[derive(Default, Clone)]
struct Server {
    opened: Arc<AtomicUsize>,
    open: Arc<AtomicUsize>,
    is_down: Arc<AtomicBool>,
    is_deaf: Arc<AtomicBool>,
}

struct Connection {
    number: usize,
    open: Arc<AtomicUsize>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.open.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Connector for Server {
    type Connection = Connection;

    fn connect(&self) -> BoxFuture<'_, Result<Connection>> {
        Box::pin(async move {
            tokio::task::yield_now().await;
            if self.is_down.load(Ordering::SeqCst) {
                return Err(Error::new(ErrorKind::Integration, "No server."));
            }
            self.open.fetch_add(1, Ordering::SeqCst);
            Ok(Connection {
                number: self.opened.fetch_add(1, Ordering::SeqCst),
                open: Arc::clone(&self.open),
            })
        })
    }

    fn is_alive<'a>(&'a self, _: &'a mut Connection, _: Duration) -> BoxFuture<'a, bool> {
        Box::pin(async move { !self.is_deaf.load(Ordering::SeqCst) })
    }
}

impl Server {
    fn count(&self) -> (usize, usize) {
        (
            self.opened.load(Ordering::SeqCst),
            self.open.load(Ordering::SeqCst),
        )
    }
}

#[tokio::test]
async fn a_connection_is_used_again() {
    let server = Server::default();
    let pool = Pool::new(server.clone(), 2);
    for _ in 0..3 {
        let lease = pool.get().await.unwrap();
        assert_eq!(lease.number, 0);
        lease.give_back();
    }
    assert_eq!(server.count(), (1, 1));
}

/// Nobody knows the state of a connection whose user stopped in the middle.
#[tokio::test]
async fn a_dropped_lease_closes_its_connection() {
    let server = Server::default();
    let pool = Pool::new(server.clone(), 1);
    drop(pool.get().await.unwrap());
    assert_eq!(server.count(), (1, 0));
    assert_eq!(pool.get().await.unwrap().number, 1);
}

#[tokio::test(start_paused = true)]
async fn the_limit_holds_and_the_wait_ends() {
    let server = Server::default();
    let pool = Pool::new(server.clone(), 1);
    let lease = pool.get().await.unwrap();
    let error = pool.get().await.err().unwrap();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    // The caller that waits gets the connection as soon as it is free.
    let (next, ()) = tokio::join!(pool.get(), async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        lease.give_back();
    });
    assert_eq!(next.unwrap().number, 0);
}

#[tokio::test(start_paused = true)]
async fn an_old_or_dead_connection_is_replaced() {
    let server = Server::default();
    let pool = Pool::new(server.clone(), 2);
    pool.get().await.unwrap().give_back();
    tokio::time::sleep(Duration::from_secs(601)).await;
    let lease = pool.get().await.unwrap();
    assert_eq!((lease.number, server.count()), (1, (2, 1)));
    lease.give_back();
    server.is_deaf.store(true, Ordering::SeqCst);
    assert_eq!(pool.get().await.unwrap().number, 2);
    assert_eq!(server.count(), (3, 0));
}

/// A failure or a caller that stops must not use up a place.
#[tokio::test]
async fn a_failed_or_dropped_connect_gives_its_place_back() {
    let server = Server::default();
    let pool = Pool::new(server.clone(), 1);
    server.is_down.store(true, Ordering::SeqCst);
    assert!(pool.get().await.is_err());
    server.is_down.store(false, Ordering::SeqCst);
    assert!(pool.get().now_or_never().is_none());
    let lease = timeout(Duration::from_secs(5), pool.get()).await;
    assert!(lease.unwrap().is_ok());
}

#[tokio::test]
async fn a_closed_pool_keeps_no_connection() {
    let server = Server::default();
    let pool = Pool::new(server.clone(), 2);
    let (first, second) = (pool.get().await.unwrap(), pool.get().await.unwrap());
    first.give_back();
    pool.close();
    assert_eq!(server.count(), (2, 1));
    second.give_back();
    assert_eq!(server.count(), (2, 0));
    assert!(pool.get().await.is_err());
}

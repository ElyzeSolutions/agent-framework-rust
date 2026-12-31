//! A door that stops work until the test opens it.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Semaphore, watch};

#[derive(Clone)]
pub struct Gate(Arc<Inner>);

struct Inner {
    arrivals: Semaphore,
    is_open: watch::Sender<bool>,
}

impl Gate {
    pub fn new() -> Self {
        Self(Arc::new(Inner {
            arrivals: Semaphore::new(0),
            is_open: watch::Sender::new(false),
        }))
    }

    /// Arrives and waits until the door is open.
    pub async fn pass(&self) {
        let mut door = self.0.is_open.subscribe();
        self.0.arrivals.add_permits(1);
        door.wait_for(|is_open| *is_open).await.unwrap();
    }

    /// Waits until one more piece of work stands at the door.
    pub async fn arrival(&self) {
        let arrival = self.0.arrivals.acquire();
        let arrival = tokio::time::timeout(Duration::from_secs(20), arrival).await;
        arrival.expect("nothing arrived").unwrap().forget();
    }

    pub fn open(&self) {
        self.0.is_open.send_replace(true);
    }
}

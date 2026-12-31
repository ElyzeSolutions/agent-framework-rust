//! Something that happens one time.

use std::sync::Arc;

use agent_framework_testkit::in_time;
use tokio::sync::Semaphore;

/// A clone is the same signal.
#[derive(Clone)]
pub(crate) struct Signal(Arc<Semaphore>);

impl Default for Signal {
    fn default() -> Self {
        Self(Arc::new(Semaphore::new(0)))
    }
}

impl Signal {
    /// A signal that was given before.
    pub(crate) fn given() -> Self {
        let signal = Self::default();
        signal.set();
        signal
    }

    pub(crate) fn set(&self) {
        self.0.close();
    }

    pub(crate) fn is_set(&self) -> bool {
        self.0.is_closed()
    }

    /// Waits without an end. The test must stop it.
    pub(crate) async fn wait(&self) {
        // Nobody adds a permit, so only the end of the semaphore ends this.
        let _ = self.0.acquire().await;
    }

    /// Waits for it in a test.
    pub(crate) async fn seen(&self) {
        in_time(self.wait()).await;
    }
}

/// Gives a signal when it goes away, also when its work is thrown away.
pub(crate) struct AtEnd(pub(crate) Signal);

impl Drop for AtEnd {
    fn drop(&mut self) {
        self.0.set();
    }
}

//! The turns that work now, for the end of the server.

use agent_framework_core::StopToken;
use tokio::sync::watch;

/// Counts the turns that work.
#[derive(Debug)]
pub(crate) struct OpenTurns {
    count: watch::Sender<usize>,
    closing: StopToken,
}

/// One turn that works, until it is dropped.
#[derive(Debug)]
pub(crate) struct OpenTurn(watch::Sender<usize>);

impl Default for OpenTurns {
    fn default() -> Self {
        Self {
            count: watch::Sender::new(0),
            closing: StopToken::new(),
        }
    }
}

impl OpenTurns {
    pub(crate) fn start(&self) -> OpenTurn {
        self.count.send_modify(|count| *count += 1);
        OpenTurn(self.count.clone())
    }

    /// Stops when the server does not wait any longer. Each turn then saves what it has.
    pub(crate) fn closing(&self) -> &StopToken {
        &self.closing
    }

    /// Stops the turns and waits until each one saved its session.
    pub(crate) async fn close(&self) {
        self.closing.stop("the server ends");
        let mut count = self.count.subscribe();
        // It fails only without a sender, and there is one in `self`.
        let _ = count.wait_for(|count| *count == 0).await;
    }
}

impl Drop for OpenTurn {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count = count.saturating_sub(1));
    }
}

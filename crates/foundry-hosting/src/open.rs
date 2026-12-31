//! The turns that work now, for the end of the server.

use std::time::Duration;

use agent_framework_core::StopToken;
use tokio::sync::watch;

/// Counts the turns of a protocol that work. The server waits for them at its end.
#[derive(Debug)]
pub struct OpenTurns {
    count: watch::Sender<usize>,
    closing: StopToken,
}

/// One turn that works, until it is dropped.
#[derive(Debug)]
#[must_use = "the turn ends when this value is dropped"]
pub struct OpenTurn(watch::Sender<usize>);

impl Default for OpenTurns {
    fn default() -> Self {
        Self {
            count: watch::Sender::new(0),
            closing: StopToken::new(),
        }
    }
}

impl OpenTurns {
    /// Counts a turn.
    pub fn start(&self) -> OpenTurn {
        self.count.send_modify(|count| *count += 1);
        OpenTurn(self.count.clone())
    }

    /// Stops when the server does not wait any longer. Each turn then saves what it has.
    #[must_use]
    pub const fn closing(&self) -> &StopToken {
        &self.closing
    }

    /// Stops the turns and waits until each one ended. Call it in [`FoundryServer::on_drain`](crate::FoundryServer::on_drain).
    pub async fn close(&self) {
        self.closing.stop("the server ends");
        self.ended().await;
    }

    /// Lets the turns finish for this time, and stops the others then.
    pub async fn finish(&self, time: Duration) {
        if tokio::time::timeout(time, self.ended()).await.is_err() {
            tracing::warn!("answers were still open when the server closed, so they stop now");
        }
        self.close().await;
    }

    async fn ended(&self) {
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

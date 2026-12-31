//! A conversation that a run has open. It closes in every case, also when nobody reads the run any more.

use agent_framework_core::telemetry::log_text;
use std::sync::Arc;

use agent_framework_program::GRACE;
use copilot_sdk::session::Session;
use tokio::runtime::Handle;
use tokio::time::timeout;

use crate::client::Connection;
use crate::desk::Desk;
use crate::locks::Locks;

pub(crate) struct Open {
    session: Arc<Session>,
    desk: Arc<Desk>,
    /// They stay until Copilot has stopped: the next run must not meet the work of this one. Empty after the end.
    held: Option<(Arc<Connection>, Locks)>,
}

impl Open {
    pub(crate) fn new(
        session: Arc<Session>,
        desk: Arc<Desk>,
        connection: Arc<Connection>,
        locks: Locks,
    ) -> Self {
        Self {
            session,
            desk,
            held: Some((connection, locks)),
        }
    }

    /// Closes the conversation after its answer, and gives the locks back. The files of the conversation stay.
    pub(crate) async fn close(mut self) -> Option<Locks> {
        self.desk.close();
        end(&self.session, false).await;
        self.held.take().map(|(_, locks)| locks)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.desk.close();
        let Some(held) = self.held.take() else {
            return;
        };
        let session = Arc::clone(&self.session);
        if let Ok(runtime) = Handle::try_current() {
            runtime.spawn(async move {
                end(&session, true).await;
                drop(held);
            });
        }
    }
}

/// `works`: Copilot still works on the answer, and nobody wants it any more.
async fn end(session: &Session, works: bool) {
    let steps = async {
        if works && let Err(error) = session.abort().await {
            tracing::debug!("GitHub Copilot did not stop its work: {}", log_text(&error));
        }
        if let Err(error) = session.disconnect().await {
            tracing::debug!(
                "GitHub Copilot did not close the conversation: {}",
                log_text(&error)
            );
        }
    };
    if timeout(GRACE, steps).await.is_err() {
        tracing::warn!("GitHub Copilot did not close the conversation in time.");
    }
}

//! Tools that an agent learns only in a run.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session, Tool, Values};

/// Gives tools that nobody knows before a run, for example the ones of a server that the program connects to.
///
/// The agent asks it in each run, so the list can change between two runs.
pub trait ToolSource: Send + Sync {
    /// The tools for a run with these values of the program. It opens the source when that is still to do.
    fn tools<'a>(
        &'a self,
        values: &'a Values,
        session: Option<&'a Session>,
    ) -> BoxFuture<'a, Result<Vec<Tool>>>;

    /// Opens the source before the first run.
    fn open(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }

    /// Ends what the source holds. A second call does nothing.
    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

pub(super) type Sources = Vec<Arc<dyn ToolSource>>;

pub(super) async fn open_all(sources: &Sources) -> Result<()> {
    for (count, source) in sources.iter().enumerate() {
        if let Err(error) = source.open().await {
            for opened in sources.iter().take(count).rev() {
                if let Err(second) = opened.close().await {
                    tracing::warn!(error = %second, "a tool source did not close after another one failed");
                }
            }
            return Err(error);
        }
    }
    Ok(())
}

pub(super) async fn close_all(sources: &Sources) -> Result<()> {
    let mut end = Ok(());
    for source in sources.iter().rev() {
        let closed = source.close().await;
        end = end.and(closed);
    }
    end
}

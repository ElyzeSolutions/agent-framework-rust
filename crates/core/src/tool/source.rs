//! Tools that an agent learns only in a run.

use agent_framework_types::Result;

use super::Tool;
use crate::{BoxFuture, Session, Values};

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

    /// The tools that the source has now, without a connection and without a wait. A closed source has none.
    fn known_tools(&self) -> Vec<Tool> {
        Vec::new()
    }

    /// Opens the source before the first run.
    fn open(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }

    /// Ends what the source holds. A second call does nothing.
    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

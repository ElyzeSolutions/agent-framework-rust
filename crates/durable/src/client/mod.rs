//! The caller of a durable agent, outside of an orchestration.
//!
//! ```no_run
//! # use agent_framework_core::{AgentExt, types::Result};
//! # use agent_framework_durable::{DurableClient, MemoryHub};
//! # async fn show(hub: MemoryHub) -> Result<()> {
//! let agent = DurableClient::new(hub).agent("assistant")?;
//! let session = agent.create_session();
//! let answer = agent.run("Hello").session(&session.session).await?;
//! println!("{}", answer.text());
//! # Ok(())
//! # }
//! ```

mod agent;
mod answer;
mod answers;
mod decided;
mod handle;
pub(crate) mod polling;
mod updates;

pub use agent::RemoteAgent;
pub use answer::RunAnswer;
pub use decided::{DecidedHandle, DecidedState};
pub use handle::RunHandle;
pub use polling::Polling;
pub use updates::LiveUpdate;

pub(crate) use answers::accepted;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{Clock, SystemClock};

use crate::backend::Backend;
use crate::live::LiveChannel;
use crate::names::AddressVersion;

/// Finds durable agents and asks them. A clone uses the same scheduler.
#[derive(Clone)]
pub struct DurableClient {
    backend: Arc<dyn Backend>,
    polling: Polling,
    version: AddressVersion,
    clock: Arc<dyn Clock>,
    live: Option<Arc<dyn LiveChannel>>,
}

impl DurableClient {
    /// A client of this scheduler.
    pub fn new(backend: impl Backend + 'static) -> Self {
        Self::shared(Arc::new(backend))
    }

    /// A client of a scheduler that other parts of the program use, too.
    #[must_use]
    pub fn shared(backend: Arc<dyn Backend>) -> Self {
        Self {
            backend,
            polling: Polling::default(),
            version: AddressVersion::default(),
            clock: Arc::new(SystemClock),
            live: None,
        }
    }

    /// Sets how often and how long a caller looks for its answer.
    #[must_use]
    pub fn with_polling(mut self, polling: Polling) -> Self {
        self.polling = polling.checked();
        self
    }

    /// Sets the generation of the addresses of new sessions. A session that has an address keeps it.
    #[must_use]
    pub fn with_version(mut self, version: AddressVersion) -> Self {
        self.version = version;
        self
    }

    /// Takes the time from this clock. It decides whether a saved answer is over.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Reads the parts of an answer from this channel, and stops turns with it. The workers need the same one, see
    /// [`DurableAgent::with_live`](crate::DurableAgent::with_live). The stream of a [`RemoteAgent`] has the parts then while the
    /// agent writes them.
    #[must_use]
    pub fn with_live(mut self, channel: Arc<dyn LiveChannel>) -> Self {
        self.live = Some(channel);
        self
    }

    /// How often and how long a caller looks for its answer.
    #[must_use]
    pub fn polling(&self) -> Polling {
        self.polling
    }

    /// The agent with this name. Nobody checks here that a worker has it: without one, a run ends with `response_timeout`.
    ///
    /// # Errors
    ///
    /// The name is empty.
    pub fn agent(&self, name: impl Into<String>) -> Result<RemoteAgent> {
        RemoteAgent::new(self.clone(), name.into())
    }
}

impl fmt::Debug for DurableClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DurableClient")
            .field("polling", &self.polling)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

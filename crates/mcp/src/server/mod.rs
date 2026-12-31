//! One server with its connections, its lists and its calls.

mod body;
mod builder;
mod call;
mod catalog;
mod connection;
mod discovery;
mod given;
mod handle;
mod host;
mod open;
mod pauses;
mod pool;
mod settings;
mod sign_in;
mod source;
mod watch;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};

pub(crate) use body::until_stopped;
pub use builder::McpServerBuilder;
pub(crate) use catalog::{Entry, keys};
pub use handle::McpServer;
pub(crate) use host::Host;
#[cfg(feature = "skills")]
pub(crate) use pauses::Pauses;
pub use settings::OnDemand;

use crate::link::McpConnector;
use crate::trace::Trace;
use pool::Pool;
use settings::Settings;

/// What the tools of a server need to run. Each tool holds it, so a tool works also when the program dropped its [`McpServer`].
pub(crate) struct Core {
    pub(crate) settings: Settings,
    pub(crate) connector: Arc<dyn McpConnector>,
    /// The program opened the only link itself. Then this crate can not make a new one.
    pub(crate) has_given_link: bool,
    pub(crate) trace: Trace,
    pub(crate) pool: Pool,
    /// No [`McpServer`] is left, only tools. Then no list is kept: its tools hold this value, and the ring would never go away.
    pub(crate) is_abandoned: AtomicBool,
    /// The number of the last link.
    pub(crate) last_generation: AtomicU64,
}

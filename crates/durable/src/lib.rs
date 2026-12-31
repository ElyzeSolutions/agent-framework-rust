//! Durable agents and workflows: a run continues after a restart of the program.
//!
//! - [`AgentSessionId`]: the address of one conversation.
//! - [`DurableSession`]: a session that knows its address.
//! - [`RunRequest`]: what a caller sends to a durable agent.
//! - [`names`]: the names that the scheduler knows. They stay the same after a restart.

pub mod names;
mod request;
mod session;
mod time;

pub use names::{AddressVersion, AgentSessionId};
pub use request::RunRequest;
pub use session::DurableSession;

use agent_framework_core::types::{Error, ErrorKind};

/// A value that has the right type and a wrong content.
fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

//! Who may use the server.
//!
//! The server can run each agent of a developer, so it is closed by default: it listens only on the own computer, each request needs
//! a token, and a page of another site can neither read an answer nor start a run.

mod guard;
mod host;
mod rules;

pub(crate) use guard::{frame, guard};
pub use host::{hostname, is_own_computer};
pub(crate) use rules::new_token;
pub use rules::{Access, SignIn, TOKEN_VARIABLE};

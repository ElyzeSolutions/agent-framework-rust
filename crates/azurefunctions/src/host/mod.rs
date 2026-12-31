//! What the Functions host and the app say to each other.

mod history;
mod invocation;
mod outcome;
mod status;
mod versions;

pub(crate) use history::restore;
pub(crate) use invocation::Invocation;
pub(crate) use outcome::Outcome;
pub(crate) use status::fit;
pub(crate) use versions::{mark, unmark};

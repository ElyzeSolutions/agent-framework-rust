//! Joins the parts of a stream into a whole answer.
//!
//! All joins work in place and move the data. So a long stream takes a time that grows with its length and not with the square of it.

mod add;
mod calls;
mod finish;
mod instructions;
mod joiner;
mod message;
mod projector;
mod runs;
mod usage;

pub use instructions::prepend_instructions;
pub use joiner::{AgentResponseJoiner, ChatResponseJoiner};
pub use projector::CumulativeUsageProjector;

//! Ways to work, for example `plan` and `execute`.
//!
//! [`ModeProvider`] tells the model in which mode it is, and gives it two tools to read and change it. The program can do the same
//! with [`Modes::current`] and [`Modes::change`].

mod modes;
mod provider;
mod texts;

pub use modes::{Modes, Notice};
pub use provider::ModeProvider;

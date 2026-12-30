//! Parts that give an agent more to work with. Each one is a context provider, and works without the others.
//!
//! - [`todo`]: a list of tasks that the model keeps itself.
//! - [`mode`]: ways to work, for example `plan` and `execute`.

pub mod mode;
mod state;
pub mod todo;
mod tools;
mod work;

pub use mode::ModeProvider;
pub use todo::TodoProvider;

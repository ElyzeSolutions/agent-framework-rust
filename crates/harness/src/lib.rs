//! Parts that give an agent more to work with. Each one is a context provider, and works without the others.
//!
//! - [`file_access`]: reads, writes and searches files that sessions can share. A person approves each call, unless the program says
//!   otherwise.
//! - [`file_memory`]: notes that the model writes for itself, one folder for each session.
//! - [`files`]: the places for these files, for example a folder that no path can leave.
//! - [`mod@todo`]: a list of tasks that the model keeps itself.
//! - [`mode`]: ways to work, for example `plan` and `execute`.

pub mod file_access;
pub mod file_memory;
pub mod files;
pub mod mode;
mod state;
pub mod todo;
mod tools;
mod work;

pub use file_access::FileAccessProvider;
pub use file_memory::FileMemoryProvider;
pub use mode::ModeProvider;
pub use todo::TodoProvider;

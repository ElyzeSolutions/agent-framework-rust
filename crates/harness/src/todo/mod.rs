//! A list of tasks that the model keeps itself.
//!
//! [`TodoProvider`] gives the model five tools and shows it the list at the start of each run. A [`TodoStore`] keeps the list: in the
//! session, in a file, or in a place of your own.

mod file;
mod item;
mod provider;
mod session;
mod texts;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session};

pub use file::TodoFileStore;
pub use item::{TodoInput, TodoItem, TodoList};
pub use provider::TodoProvider;
pub use session::TodoSessionStore;

/// Keeps the todo lists of sessions.
///
/// The provider never calls it for one session twice at the same time to change a list. A store that several processes use must
/// protect the list itself.
pub trait TodoStore: Send + Sync {
    /// Loads the list of a session. A session without a list has an empty one. A damaged list is an error, and never an empty list.
    fn load<'a>(
        &'a self,
        session: &'a Session,
        source_id: &'a str,
    ) -> BoxFuture<'a, Result<TodoList>>;

    /// Saves the whole list of a session. A list with a blank title is an error, because nobody could load it again. The old list then
    /// stays.
    fn save<'a>(
        &'a self,
        session: &'a Session,
        source_id: &'a str,
        list: TodoList,
    ) -> BoxFuture<'a, Result<()>>;
}

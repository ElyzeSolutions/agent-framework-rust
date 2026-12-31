//! Gives the model the list and the tools for it.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Json, Session, Tool, ToolError, Turn};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::texts::INSTRUCTIONS;
use super::{TodoInput, TodoItem, TodoList, TodoSessionStore, TodoStore};
use crate::tools::{NoInput, list_of, object, tool};
use crate::work::Locks;

/// Changes to one list go one after the other, also when two agents of this process share the session.
static LOCKS: Locks<(String, String)> = Locks::new();

/// Makes the text of the message with the list.
type WriteList = dyn Fn(&[TodoItem]) -> String + Send + Sync;

/// Lets the model keep a list of tasks.
///
/// It adds the tools `todos_add`, `todos_complete`, `todos_remove`, `todos_get_remaining` and `todos_get_all`, instructions, and one
/// message with the list as it is at the start of the run. The model can call the tools at the same time: no change is lost.
///
/// ```
/// use agent_framework_harness::todo::{TodoFileStore, TodoProvider};
///
/// let in_the_session = TodoProvider::new();
/// let in_files = TodoProvider::new().with_store(TodoFileStore::new("todos"));
/// ```
#[derive(Clone)]
pub struct TodoProvider {
    id: Arc<str>,
    instructions: Arc<str>,
    store: Arc<dyn TodoStore>,
    write: Arc<WriteList>,
    shows_list: bool,
}

impl fmt::Debug for TodoProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("TodoProvider");
        debug.field("id", &self.id).finish_non_exhaustive()
    }
}

impl Default for TodoProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl TodoProvider {
    /// The usual id of the provider.
    pub const ID: &'static str = "todo";

    /// A provider with the usual texts. It keeps the list in the session.
    #[must_use]
    pub fn new() -> Self {
        Self {
            id: Self::ID.into(),
            instructions: INSTRUCTIONS.into(),
            store: Arc::new(TodoSessionStore),
            write: Arc::new(text_of),
            shows_list: true,
        }
    }

    /// Sets the id. The list is kept under it, so two providers with two ids have two lists.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = id.into();
        self
    }

    /// Sets the instructions. An empty text keeps the usual ones.
    #[must_use]
    pub fn with_instructions(mut self, instructions: &str) -> Self {
        if !instructions.is_empty() {
            self.instructions = instructions.into();
        }
        self
    }

    /// Sets where the list is kept.
    #[must_use]
    pub fn with_store(mut self, store: impl TodoStore + 'static) -> Self {
        self.store = Arc::new(store);
        self
    }

    /// Writes the message with the list in its own way. The model sees this text at the start of each run.
    #[must_use]
    pub fn with_list_message(
        mut self,
        write: impl Fn(&[TodoItem]) -> String + Send + Sync + 'static,
    ) -> Self {
        self.write = Arc::new(write);
        self
    }

    /// The model does not get the list at the start of a run, also with a text of its own. It can still ask for it with a tool.
    #[must_use]
    pub fn without_list_message(mut self) -> Self {
        self.shows_list = false;
        self
    }

    /// All items of a session, in the order in which they came.
    ///
    /// # Errors
    ///
    /// The store fails, or the saved list is damaged.
    pub async fn items(&self, session: &Session) -> Result<Vec<TodoItem>> {
        Ok(self.list(session).load().await?.items().to_vec())
    }

    /// The items of a session that are not complete.
    ///
    /// # Errors
    ///
    /// The store failed, or the list is damaged.
    pub async fn open_items(&self, session: &Session) -> Result<Vec<TodoItem>> {
        let list = self.list(session).load().await?;
        let open = list.items().iter().filter(|item| !item.is_complete);
        Ok(open.cloned().collect())
    }

    fn list(&self, session: &Session) -> List {
        List {
            id: Arc::clone(&self.id),
            store: Arc::clone(&self.store),
            session: session.clone(),
        }
    }
}

impl ContextProvider for TodoProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::TODO_PROVIDER);
        Box::pin(async move {
            let list = self.list(&turn.session);
            let items = list.load().await?;
            turn.add_instructions(&*self.instructions);
            for tool in list.tools() {
                turn.add_tool(tool);
            }
            if self.shows_list {
                let message = Message::user((self.write)(items.items()));
                turn.add_messages(&self.id, [message]);
            }
            Ok(())
        })
    }
}

fn text_of(items: &[TodoItem]) -> String {
    let mut lines = vec!["### Current todo list".to_owned()];
    if items.is_empty() {
        lines.push("- none yet".to_owned());
    }
    lines.extend(items.iter().map(ToString::to_string));
    lines.join("\n")
}

/// The list of one session.
#[derive(Clone)]
struct List {
    id: Arc<str>,
    store: Arc<dyn TodoStore>,
    session: Session,
}

impl List {
    async fn load(&self) -> Result<TodoList> {
        self.store.load(&self.session, &self.id).await
    }

    /// Loads, changes and saves the list while nobody else changes it. The answer of `change` says whether there is something to save.
    async fn change<T>(&self, change: impl FnOnce(&mut TodoList) -> (bool, T)) -> Result<T> {
        let key = (self.id.to_string(), self.session.id().to_owned());
        let _held = LOCKS.hold(key).await;
        let mut list = self.load().await?;
        let (has_changed, value) = change(&mut list);
        if has_changed {
            self.store.save(&self.session, &self.id, list).await?;
        }
        Ok(value)
    }

    async fn add(self, input: Add) -> Result<Json<Vec<TodoItem>>, ToolError> {
        if input.todos.is_empty() {
            return Err(ToolError::message("todos must contain at least one item."));
        }
        // One bad entry stops the whole call, before anything changes.
        let todos = input.todos.into_iter().map(TodoInput::try_from);
        let todos: Vec<TodoInput> = todos.collect::<Result<_>>()?;
        let add = |list: &mut TodoList| {
            let new = todos.into_iter().map(|todo| list.add(todo).clone());
            (true, new.collect())
        };
        Ok(Json(self.change(add).await?))
    }

    async fn complete(self, input: Complete) -> Result<Json<Completed>, ToolError> {
        if input.items.is_empty() {
            return Err(ToolError::message("items must contain at least one entry."));
        }
        // The model must think about the reason. Nobody keeps it.
        if input.items.iter().any(|item| item.reason.trim().is_empty()) {
            let text = "Todo complete input reason must be a non-empty string.";
            return Err(ToolError::message(text));
        }
        let ids = input.items.iter().map(|item| item.id).collect();
        let complete = |list: &mut TodoList| {
            let completed = list.complete(&ids);
            (completed > 0, completed)
        };
        let completed = self.change(complete).await?;
        Ok(Json(Completed { completed }))
    }

    async fn remove(self, input: Remove) -> Result<Json<Removed>, ToolError> {
        if input.ids.is_empty() {
            let text = "ids must contain at least one todo ID.";
            return Err(ToolError::message(text));
        }
        let remove = |list: &mut TodoList| {
            let removed = list.remove(&input.ids);
            (removed > 0, removed)
        };
        let removed = self.change(remove).await?;
        Ok(Json(Removed { removed }))
    }

    async fn remaining(self, _: NoInput) -> Result<Json<Vec<TodoItem>>, ToolError> {
        let mut items = self.load().await?.items().to_vec();
        items.retain(|item| !item.is_complete);
        Ok(Json(items))
    }

    async fn all(self, _: NoInput) -> Result<Json<Vec<TodoItem>>, ToolError> {
        Ok(Json(self.load().await?.items().to_vec()))
    }

    fn tools(&self) -> [Tool; 5] {
        let text = json!({"type": "string"});
        let number = json!({"type": "integer"});
        let todo = object(&json!({"title": text, "description": text}), &["title"]);
        let done = object(&json!({"id": number, "reason": text}), &["id", "reason"]);
        let list = |name: &str, items: &Value| object(&json!({name: list_of(items)}), &[name]);
        [
            tool(
                self,
                "todos_add",
                "Add one or more todo items for the current session.",
                list("todos", &todo),
                Self::add,
            ),
            tool(
                self,
                "todos_complete",
                "Mark one or more todo items as complete.\n\nEach entry has an id (int) and a reason (string) describing \
                 how/why the item was completed.",
                list("items", &done),
                Self::complete,
            ),
            tool(
                self,
                "todos_remove",
                "Remove one or more todo items by ID.",
                list("ids", &number),
                Self::remove,
            ),
            tool(
                self,
                "todos_get_remaining",
                "Retrieve only incomplete todo items for the current session.",
                object(&json!({}), &[]),
                Self::remaining,
            ),
            tool(
                self,
                "todos_get_all",
                "Retrieve all todo items for the current session.",
                object(&json!({}), &[]),
                Self::all,
            ),
        ]
    }
}

/// The input of `todos_add`.
#[derive(Deserialize)]
struct Add {
    todos: Vec<Value>,
}

/// The input of `todos_complete`.
#[derive(Deserialize)]
struct Complete {
    items: Vec<Finished>,
}

#[derive(Deserialize)]
struct Finished {
    id: i64,
    reason: String,
}

#[derive(Serialize)]
struct Completed {
    completed: usize,
}

/// The input of `todos_remove`.
#[derive(Deserialize)]
struct Remove {
    ids: BTreeSet<i64>,
}

#[derive(Serialize)]
struct Removed {
    removed: usize,
}

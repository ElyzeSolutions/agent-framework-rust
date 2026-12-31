//! Where conversations live.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_hosting::{Owner, Shelf, ShelfLimits};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::items::id_of;
use crate::page::{Page, Part};

/// A conversation without its items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    /// The id.
    pub id: String,
    /// When it began, in seconds since 1970.
    pub created_at: i64,
    /// Notes of the program: names with texts.
    #[serde(default)]
    pub metadata: JsonMap,
}

/// Keeps conversations and their items. Each call has the owner, and a store never gives anything of another one: for the caller it is
/// then as if the conversation was not there.
///
/// An item is the JSON of the API with an `id`.
pub trait ConversationStore: Send + Sync {
    /// Keeps a new conversation. `false`: the owner has one with this id.
    fn create<'a>(&'a self, owner: &'a Owner, new: &'a Conversation)
    -> BoxFuture<'a, Result<bool>>;

    /// Reads a conversation.
    fn get<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Conversation>>>;

    /// Writes the notes of a conversation. `false`: there is none with this id.
    fn update<'a>(
        &'a self,
        owner: &'a Owner,
        changed: &'a Conversation,
    ) -> BoxFuture<'a, Result<bool>>;

    /// Deletes a conversation with its items. `false`: there is none with this id.
    fn delete<'a>(&'a self, owner: &'a Owner, id: &'a str) -> BoxFuture<'a, Result<bool>>;

    /// The conversations whose note `agent_id` has this value, the newest one first.
    fn of_agent<'a>(
        &'a self,
        owner: &'a Owner,
        agent_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Conversation>>>;

    /// Adds items at the end, all of them or none. `false`: there is no conversation with this id. An item with an id that is there
    /// already is an error.
    fn add<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        items: Vec<Value>,
    ) -> BoxFuture<'a, Result<bool>>;

    /// A page of the items. `None`: there is no conversation with this id.
    fn items<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        page: &'a Page,
    ) -> BoxFuture<'a, Result<Option<Part<Value>>>>;

    /// One item.
    fn item<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        item_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>>>;

    /// Deletes an item. `false`: there is none with this id.
    fn delete_item<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        item_id: &'a str,
    ) -> BoxFuture<'a, Result<bool>>;
}

/// Keeps the conversations that were used last in memory. They are gone with the process.
#[derive(Debug)]
pub struct MemoryConversations {
    rows: Shelf<(Owner, String), Arc<Mutex<Row>>>,
    /// A new conversation and an old one with the same id must not cross.
    creating: Mutex<()>,
    /// The ids of an owner in the order of their creation.
    ids: Shelf<Owner, Arc<Mutex<Vec<String>>>>,
}

#[derive(Debug)]
struct Row {
    head: Conversation,
    items: Vec<Arc<Value>>,
    ids: HashSet<String>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MemoryConversations {
    /// An empty store with these limits.
    #[must_use]
    pub fn new(limits: ShelfLimits) -> Self {
        Self {
            rows: Shelf::new(limits),
            creating: Mutex::default(),
            ids: Shelf::new(limits),
        }
    }

    fn row<T>(&self, owner: &Owner, id: &str, read: impl FnOnce(&mut Row) -> T) -> Option<T> {
        let row = self.rows.get(&(owner.clone(), id.to_owned()))?;
        let mut row = lock(&row);
        Some(read(&mut row))
    }

    fn insert(&self, owner: &Owner, new: &Conversation) -> bool {
        let _alone = lock(&self.creating);
        let key = (owner.clone(), new.id.clone());
        if self.rows.get(&key).is_some() {
            return false;
        }
        let row = Row {
            head: new.clone(),
            items: Vec::new(),
            ids: HashSet::new(),
        };
        self.rows.put(key, Arc::new(Mutex::new(row)));
        let ids = self.ids.get(owner).unwrap_or_default();
        lock(&ids).push(new.id.clone());
        self.ids.put(owner.clone(), ids);
        true
    }

    fn of(&self, owner: &Owner, agent_id: &str) -> Vec<Conversation> {
        let Some(ids) = self.ids.get(owner) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        // The shelf forgets a conversation after a time. Its id goes away here.
        lock(&ids).retain(|id| {
            let head = self.row(owner, id, |row| row.head.clone());
            let is_here = head.is_some();
            found.extend(head.filter(|head| {
                head.metadata.get("agent_id").and_then(Value::as_str) == Some(agent_id)
            }));
            is_here
        });
        found.reverse();
        found
    }
}

impl Default for MemoryConversations {
    /// 1000 conversations, each for one hour after its last use.
    fn default() -> Self {
        Self::new(ShelfLimits::default())
    }
}

fn add(row: &mut Row, items: Vec<Value>) -> Result<()> {
    let mut fresh = HashSet::new();
    for item in &items {
        let id = id_of(item);
        if id.is_empty() {
            let text = "An item of a conversation needs an id.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        if row.ids.contains(id) || !fresh.insert(id.to_owned()) {
            let text = format!("The conversation has an item with the id '{id}' already.");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
    }
    row.ids.extend(fresh);
    row.items.extend(items.into_iter().map(Arc::new));
    Ok(())
}

fn ready<'a, T: Send + 'a>(value: Result<T>) -> BoxFuture<'a, Result<T>> {
    Box::pin(std::future::ready(value))
}

impl ConversationStore for MemoryConversations {
    fn create<'a>(
        &'a self,
        owner: &'a Owner,
        new: &'a Conversation,
    ) -> BoxFuture<'a, Result<bool>> {
        ready(Ok(self.insert(owner, new)))
    }

    fn get<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Conversation>>> {
        ready(Ok(self.row(owner, id, |row| row.head.clone())))
    }

    fn update<'a>(
        &'a self,
        owner: &'a Owner,
        changed: &'a Conversation,
    ) -> BoxFuture<'a, Result<bool>> {
        let change = |row: &mut Row| row.head.metadata.clone_from(&changed.metadata);
        ready(Ok(self.row(owner, &changed.id, change).is_some()))
    }

    fn delete<'a>(&'a self, owner: &'a Owner, id: &'a str) -> BoxFuture<'a, Result<bool>> {
        let row = self.rows.remove(&(owner.clone(), id.to_owned()));
        ready(Ok(row.is_some()))
    }

    fn of_agent<'a>(
        &'a self,
        owner: &'a Owner,
        agent_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Conversation>>> {
        ready(Ok(self.of(owner, agent_id)))
    }

    fn add<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        items: Vec<Value>,
    ) -> BoxFuture<'a, Result<bool>> {
        let added = self.row(owner, id, |row| add(row, items)).transpose();
        ready(added.map(|added| added.is_some()))
    }

    fn items<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        page: &'a Page,
    ) -> BoxFuture<'a, Result<Option<Part<Value>>>> {
        let part = self.row(owner, id, |row| page.cut(&row.items, |item| id_of(item)));
        ready(Ok(part.map(|part| Part {
            items: part.items.iter().map(|item| Value::clone(item)).collect(),
            has_more: part.has_more,
        })))
    }

    fn item<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        item_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>>> {
        let find = |row: &mut Row| {
            if !row.ids.contains(item_id) {
                return None;
            }
            let mut items = row.items.iter();
            items
                .find(|item| id_of(item) == item_id)
                .map(|item| Value::clone(item))
        };
        ready(Ok(self.row(owner, id, find).flatten()))
    }

    fn delete_item<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        item_id: &'a str,
    ) -> BoxFuture<'a, Result<bool>> {
        let delete = |row: &mut Row| {
            row.items.retain(|item| id_of(item) != item_id);
            row.ids.remove(item_id)
        };
        ready(Ok(self.row(owner, id, delete) == Some(true)))
    }
}

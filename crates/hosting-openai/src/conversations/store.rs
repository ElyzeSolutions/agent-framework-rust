//! Where conversations live.

use std::cmp::Reverse;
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
#[non_exhaustive]
pub struct Conversation {
    /// The id.
    pub id: String,
    /// When it began, in seconds since 1970.
    pub created_at: i64,
    /// Notes of the program: names with texts.
    #[serde(default)]
    pub metadata: JsonMap,
}

impl Conversation {
    /// A conversation. The time is in seconds since 1970.
    #[must_use]
    pub fn new(id: impl Into<String>, created_at: i64, metadata: JsonMap) -> Self {
        Self {
            id: id.into(),
            created_at,
            metadata,
        }
    }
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

/// Keeps the conversations that were used last in memory. They are gone with the process. A person with many conversations loses the own
/// old ones, and not the ones of others.
#[derive(Debug)]
pub struct MemoryConversations {
    rows: Shelf<(Owner, String), Arc<Mutex<Row>>>,
    /// How many conversations began. A new one and an old one with the same id must not cross, so only one begins at a time.
    begun: Mutex<u64>,
}

#[derive(Debug)]
struct Row {
    head: Conversation,
    /// Its place in the order of the creation.
    place: u64,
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
            rows: Shelf::new(limits).shared_by(|(owner, _): &(Owner, String)| Some(owner.clone())),
            begun: Mutex::default(),
        }
    }

    fn row<T>(&self, owner: &Owner, id: &str, read: impl FnOnce(&mut Row) -> T) -> Option<T> {
        let row = self.rows.get(&(owner.clone(), id.to_owned()))?;
        let mut row = lock(&row);
        Some(read(&mut row))
    }

    fn insert(&self, owner: &Owner, new: &Conversation) -> bool {
        let mut begun = lock(&self.begun);
        let key = (owner.clone(), new.id.clone());
        if self.rows.get(&key).is_some() {
            return false;
        }
        *begun += 1;
        let row = Row {
            head: new.clone(),
            place: *begun,
            items: Vec::new(),
            ids: HashSet::new(),
        };
        self.rows.put(key, Arc::new(Mutex::new(row)));
        true
    }

    fn of(&self, owner: &Owner, agent_id: &str) -> Vec<Conversation> {
        let rows = self.rows.find(|(of, _)| of == owner);
        let heads = rows.iter().map(|row| {
            let row = lock(row);
            (row.place, row.head.clone())
        });
        let mut found: Vec<_> = heads
            .filter(|(_, head)| {
                head.metadata.get("agent_id").and_then(Value::as_str) == Some(agent_id)
            })
            .collect();
        found.sort_unstable_by_key(|(place, _)| Reverse(*place));
        found.into_iter().map(|(_, head)| head).collect()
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

//! Where conversations live.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_hosting::{HostError, Owner, Shelf, ShelfLimits, json_bytes};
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
///
/// A conversation that is too large takes no more items, and the error says so to the caller. People can still read it. A run that makes
/// it too large ends well, and the next one gets the error.
#[derive(Debug)]
pub struct MemoryConversations {
    rows: Shelf<(Owner, String), Arc<Mutex<Row>>>,
    /// How many conversations began. A new one and an old one with the same id must not cross, so only one begins at a time.
    begun: Mutex<u64>,
    /// The most bytes of one conversation, and of all together.
    bytes: usize,
    total: usize,
}

#[derive(Debug)]
struct Row {
    head: Conversation,
    /// Its place in the order of the creation.
    place: u64,
    items: Vec<Arc<Value>>,
    ids: HashSet<String>,
    /// The JSON of the items.
    bytes: usize,
}

impl Row {
    fn bytes(&self) -> usize {
        // The notes are short, and only a program can change them without the limits of the API.
        self.bytes.saturating_add(size_of(&self.head.metadata))
    }
}

/// A [`Value`] always has a JSON form.
fn size_of(value: &(impl Serialize + ?Sized)) -> usize {
    json_bytes(value).unwrap_or(usize::MAX)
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
            bytes: 32 * 1024 * 1024,
            total: usize::MAX,
        }
        .total_bytes(1024 * 1024 * 1024)
    }

    /// The most bytes of the JSON of one conversation. Without this setting: 32 MiB, as for a session.
    #[must_use]
    pub fn conversation_bytes(mut self, most: usize) -> Self {
        self.bytes = most;
        self
    }

    /// The most bytes of the JSON of all conversations together. Without this setting: 1 GiB. One can never have more than this. Above it,
    /// the owner with the most bytes loses the conversation that was not used for the longest time.
    ///
    /// Call it before the first conversation.
    #[must_use]
    pub fn total_bytes(mut self, most: usize) -> Self {
        self.total = most;
        self.rows = self.rows.weighing(most, |row| lock(row).bytes());
        self
    }

    fn row<T>(&self, owner: &Owner, id: &str, read: impl FnOnce(&mut Row) -> T) -> Option<T> {
        let row = self.rows.get(&(owner.clone(), id.to_owned()))?;
        let mut row = lock(&row);
        Some(read(&mut row))
    }

    /// The same for a call that changes the size of the conversation.
    fn change<T>(&self, owner: &Owner, id: &str, change: impl FnOnce(&mut Row) -> T) -> Option<T> {
        let changed = self.row(owner, id, change);
        // The row is free again: the shelf locks it to weigh it.
        self.rows.weigh_again(&(owner.clone(), id.to_owned()));
        changed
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
            bytes: 0,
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
    /// 1000 conversations with 1 GiB together, each with at most 32 MiB and for one hour after its last use.
    fn default() -> Self {
        Self::new(ShelfLimits::default())
    }
}

fn add(row: &mut Row, items: Vec<Value>, most: usize) -> Result<()> {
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
    let bytes = items.iter().map(size_of).fold(0, usize::saturating_add);
    if row.bytes().saturating_add(bytes) > most {
        let text = "The conversation is larger than the store of the conversations allows.";
        return Err(Error::new(ErrorKind::Storage, text).with_source(HostError::too_long()));
    }
    row.bytes += bytes;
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
        ready(Ok(self.change(owner, &changed.id, change).is_some()))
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
        let most = self.bytes.min(self.total);
        let added = self.change(owner, id, |row| add(row, items, most));
        let added = added.transpose();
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
            let gone = row.items.extract_if(.., |item| id_of(item) == item_id);
            row.bytes -= gone.map(|item| size_of(&*item)).sum::<usize>();
            row.ids.remove(item_id)
        };
        ready(Ok(self.change(owner, id, delete) == Some(true)))
    }
}

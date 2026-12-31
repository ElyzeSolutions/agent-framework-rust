//! Where answers and their items stay.

mod file;
mod memory;
mod service;

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{CallId, StoreError, StoreErrorKind, StoreResult};
use serde_json::Value;

pub use file::FileResponses;
pub use memory::MemoryResponses;
pub use service::ServiceResponses;

use crate::convert::text;

/// For whom a store works. Both come from the headers of the service, never from the body of a request.
#[derive(Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResponseOwner {
    /// The user. `None` is everybody on your own machine.
    pub user: Option<Arc<str>>,
    /// The call of the service. The storage of the project finds the user with it.
    pub call: Option<CallId>,
}

impl fmt::Debug for ResponseOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ResponseOwner")
    }
}

impl ResponseOwner {
    /// An owner with this id of the service.
    #[must_use]
    pub fn new(user: Option<Arc<str>>, call: Option<CallId>) -> Self {
        Self { user, call }
    }
}

/// A part of the input of an answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ItemPage {
    /// How many items, from 1 to 100.
    pub limit: usize,
    /// The oldest item first.
    pub is_ascending: bool,
    /// Only items behind the one with this id.
    pub after: Option<String>,
    /// Only items before the one with this id.
    pub before: Option<String>,
}

/// Keeps answers, their input and their conversations.
///
/// Each method works only for its owner. What another user has looks as if it is not there. A program can bring its own store: check it
/// with two owners that use the same ids.
pub trait ResponseStore: Send + Sync {
    /// Keeps a new answer. `input` has the new items of the caller. `history` has the ids of the items before them.
    ///
    /// The kind of the error is [`Exists`](StoreErrorKind::Exists) when the owner has an answer with this id.
    fn create<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        response: JsonMap,
        input: Vec<JsonMap>,
        history: Vec<String>,
    ) -> BoxFuture<'a, StoreResult<()>>;

    /// Reads an answer.
    fn get<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<JsonMap>>>;

    /// Writes the new state of an answer. The kind of the error is [`NotFound`](StoreErrorKind::NotFound) without one.
    fn update<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        response: JsonMap,
    ) -> BoxFuture<'a, StoreResult<()>>;

    /// Deletes an answer. The answer is false when there was none.
    fn delete<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>>;

    /// The items before an answer and its input. `None`: there is no such answer.
    fn input_items<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
        page: ItemPage,
    ) -> BoxFuture<'a, StoreResult<Option<Vec<JsonMap>>>>;

    /// The items with these ids, in this order. `None` stands for an item that is not there.
    fn items<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        ids: &'a [String],
    ) -> BoxFuture<'a, StoreResult<Vec<Option<JsonMap>>>>;

    /// The ids of all items of an answer or of a conversation, the oldest first. A `limit` gives only the last ones.
    fn history<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        previous: Option<&'a str>,
        conversation: Option<&'a str>,
        limit: Option<usize>,
    ) -> BoxFuture<'a, StoreResult<Vec<String>>>;
}

fn exists() -> StoreError {
    let text = "There is an answer with this id already.";
    StoreError::new(StoreErrorKind::Exists, text)
}

fn missing() -> StoreError {
    StoreError::new(StoreErrorKind::NotFound, "There is no answer with this id.")
}

fn id_of(value: &JsonMap) -> &str {
    text(value, "id").unwrap_or_default()
}

/// The conversation of an answer.
pub(crate) fn conversation_of(response: &JsonMap) -> Option<&str> {
    let conversation = response.get("conversation")?;
    let id = conversation.get("id").unwrap_or(conversation).as_str();
    id.filter(|id| !id.is_empty())
}

/// The output of an answer.
fn output_of(response: &JsonMap) -> impl Iterator<Item = &JsonMap> {
    let output = response.get("output").and_then(Value::as_array);
    output.into_iter().flatten().filter_map(Value::as_object)
}

/// Each id one time, at its first place.
fn without_copies(mut ids: Vec<String>, limit: Option<usize>) -> Vec<String> {
    let mut known = HashSet::new();
    ids.retain(|id| known.insert(id.clone()));
    match limit {
        Some(limit) => ids.split_off(ids.len().saturating_sub(limit)),
        None => ids,
    }
}

impl ItemPage {
    /// The ids of this page. An unknown mark counts as no mark, as in the server packages of Microsoft.
    fn of(&self, mut ids: Vec<String>) -> Vec<String> {
        if !self.is_ascending {
            ids.reverse();
        }
        let place = |ids: &[String], mark: &Option<String>| {
            let mark = mark.as_ref()?;
            ids.iter().position(|id| id == mark)
        };
        if let Some(place) = place(&ids, &self.after) {
            ids.drain(..=place);
        }
        if let Some(place) = place(&ids, &self.before) {
            ids.truncate(place);
        }
        ids.truncate(self.limit.clamp(1, 100));
        ids
    }
}

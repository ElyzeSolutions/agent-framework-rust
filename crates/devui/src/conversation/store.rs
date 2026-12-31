//! All conversations of a server.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::{JsonMap, Message, Result};
use agent_framework_core::{HistoryStore as _, Session};
use agent_framework_hosting::{TurnGuard, Turns, new_id};
use serde_json::{Value, json};

use super::ConversationCheckpoints;
use super::items::{read_items, show_message, show_part};
use crate::Refusal;
use crate::json::Json as _;
use crate::refusal::Answer;

/// The most conversations. Then the oldest one goes.
const MOST: usize = 1000;
/// The most spans that a conversation keeps for the screen.
const MOST_TRACES: usize = 2000;

/// One conversation. All clones are the same one.
#[derive(Clone)]
pub struct Conversation(Arc<Inner>);

struct Inner {
    id: String,
    created_at: u64,
    session: Session,
    checkpoints: ConversationCheckpoints,
    facts: Mutex<Facts>,
}

#[derive(Default)]
struct Facts {
    metadata: JsonMap,
    traces: VecDeque<Value>,
}

impl std::fmt::Debug for Conversation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Conversation")
            .field("id", &self.0.id)
            .finish_non_exhaustive()
    }
}

/// The direction of a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    /// The oldest one first.
    #[default]
    Ascending,
    /// The newest one first.
    Descending,
}

/// A part of the items of a conversation.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ItemPage {
    /// The items.
    pub items: Vec<Value>,
    /// More items follow.
    pub has_more: bool,
}

impl Conversation {
    fn new(id: Option<String>, metadata: JsonMap) -> Self {
        let id = id.unwrap_or_else(|| new_id("conv"));
        let facts = Facts {
            metadata,
            traces: VecDeque::new(),
        };
        Self(Arc::new(Inner {
            session: Session::with_id(&id),
            id,
            created_at: now(),
            checkpoints: ConversationCheckpoints::new(),
            facts: Mutex::new(facts),
        }))
    }

    fn facts(&self) -> MutexGuard<'_, Facts> {
        self.0.facts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// The session for a run of an agent.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.0.session
    }

    /// The checkpoints of the workflows that ran in it.
    #[must_use]
    pub fn checkpoints(&self) -> &ConversationCheckpoints {
        &self.0.checkpoints
    }

    /// The facts that the caller keeps with it.
    #[must_use]
    pub fn metadata(&self) -> JsonMap {
        self.facts().metadata.clone()
    }

    /// The form of the service of OpenAI.
    #[must_use]
    pub fn to_json(&self) -> Value {
        self.show(&self.metadata())
    }

    fn show(&self, metadata: &JsonMap) -> Value {
        json!({
            "id": self.0.id,
            "object": "conversation",
            "created_at": self.0.created_at,
            "metadata": metadata,
        })
    }

    /// Keeps a finished span for the screen.
    pub fn add_trace(&self, span: Value) {
        let mut facts = self.facts();
        facts.traces.push_back(span);
        while facts.traces.len() > MOST_TRACES {
            facts.traces.pop_front();
        }
    }

    /// The finished spans, the oldest one first.
    #[must_use]
    pub fn traces(&self) -> Vec<Value> {
        self.facts().traces.iter().cloned().collect()
    }

    /// The messages of the session, the oldest one first.
    ///
    /// # Errors
    ///
    /// The session has other values under the key of the messages.
    pub async fn messages(&self) -> Result<Vec<Message>> {
        SessionHistory::new().load(&self.0.session).await
    }

    /// Adds messages after the ones that are here.
    ///
    /// # Errors
    ///
    /// The session has other values under the key of the messages.
    pub async fn add_messages(&self, messages: &[Message]) -> Result<()> {
        let mut all = self.messages().await?;
        all.extend_from_slice(messages);
        // The history looks for messages that it has. With all of them, a text that comes a second time is a new message.
        SessionHistory::new().save(&self.0.session, &all).await
    }

    async fn all_items(&self) -> Result<Vec<Value>> {
        let messages = self.messages().await?;
        let messages = messages.iter().enumerate();
        let mut items: Vec<Value> = messages
            .flat_map(|(place, message)| show_message(place, message))
            .collect();
        items.extend(self.0.checkpoints.items());
        Ok(items)
    }

    /// Some of the items: messages, calls, results and checkpoints.
    ///
    /// # Errors
    ///
    /// The session has other values under the key of the messages.
    pub async fn items(&self, limit: usize, after: Option<&str>, order: Order) -> Result<ItemPage> {
        let mut items = self.all_items().await?;
        if order == Order::Descending {
            items.reverse();
        }
        let place = after.and_then(|after| items.iter().position(|item| *item.at("id") == *after));
        let start = place.map_or(0, |place| place + 1);
        let has_more = items.len() > start.saturating_add(limit);
        let items = items.into_iter().skip(start).take(limit).collect();
        Ok(ItemPage { items, has_more })
    }

    /// One item. A checkpoint comes with all of its content.
    ///
    /// # Errors
    ///
    /// The session has other values under the key of the messages.
    pub async fn item(&self, id: &str) -> Result<Option<Value>> {
        if let Some(checkpoint) = id.strip_prefix("checkpoint_") {
            return Ok(self.0.checkpoints.item(checkpoint));
        }
        let items = self.all_items().await?;
        Ok(items.into_iter().find(|item| *item.at("id") == *id))
    }
}

fn now() -> u64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.map_or(0, |time| time.as_secs())
}

/// All conversations, in the order in which they began.
#[derive(Default)]
pub struct Conversations {
    all: Mutex<Rows>,
    turns: Turns<String>,
}

#[derive(Default)]
struct Rows {
    by_number: BTreeMap<u64, Conversation>,
    numbers: std::collections::HashMap<String, u64>,
    next: u64,
}

impl std::fmt::Debug for Conversations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.rows().by_number.len();
        f.debug_struct("Conversations")
            .field("count", &count)
            .finish()
    }
}

fn not_found(id: &str) -> Refusal {
    Refusal::missing(&format!("Conversation {id} not found"))
}

impl Conversations {
    /// No conversations yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn rows(&self) -> MutexGuard<'_, Rows> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a conversation. Without an id it gets a new one. An id that is here already gives the conversation that is here.
    pub fn create(&self, metadata: JsonMap, id: Option<String>) -> Conversation {
        let mut rows = self.rows();
        let known = id.as_ref().and_then(|id| rows.get(id));
        if let Some(conversation) = known {
            return conversation;
        }
        let conversation = Conversation::new(id, metadata);
        let number = rows.next;
        rows.next += 1;
        rows.numbers.insert(conversation.id().to_owned(), number);
        rows.by_number.insert(number, conversation.clone());
        while rows.by_number.len() > MOST {
            if let Some((_, old)) = rows.by_number.pop_first() {
                rows.numbers.remove(old.id());
            }
        }
        conversation
    }

    /// The conversation with this id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<Conversation> {
        self.rows().get(id)
    }

    /// Changes the facts of a conversation.
    ///
    /// # Errors
    ///
    /// There is none with this id.
    pub fn update(&self, id: &str, metadata: JsonMap) -> Answer<Conversation> {
        let conversation = self.get(id).ok_or_else(|| not_found(id))?;
        conversation.facts().metadata = metadata;
        Ok(conversation)
    }

    /// Deletes a conversation with its messages and checkpoints.
    ///
    /// # Errors
    ///
    /// There is none with this id.
    pub fn delete(&self, id: &str) -> Answer<Value> {
        let mut rows = self.rows();
        let number = rows.numbers.remove(id).ok_or_else(|| not_found(id))?;
        rows.by_number.remove(&number);
        Ok(json!({ "id": id, "object": "conversation.deleted", "deleted": true }))
    }

    /// The conversations with these facts, the newest one first.
    #[must_use]
    pub fn list(&self, filter: &[(&str, &str)]) -> Vec<Value> {
        let all: Vec<Conversation> = self.rows().by_number.values().rev().cloned().collect();
        let rows = all.into_iter().filter_map(|conversation| {
            let mut metadata = conversation.metadata();
            let fits = |(name, value): &(&str, &str)| {
                metadata.get(*name).and_then(Value::as_str) == Some(*value)
            };
            if !filter.iter().all(fits) {
                return None;
            }
            if metadata
                .get("type")
                .is_some_and(|kind| kind == "workflow_session")
            {
                let summary = conversation.checkpoints().summary();
                metadata.insert("checkpoint_summary".to_owned(), summary);
            }
            Some(conversation.show(&metadata))
        });
        rows.collect()
    }

    /// Waits until nobody else works in the conversation.
    pub async fn turn(&self, id: &str) -> TurnGuard {
        self.turns.wait(&id.to_owned()).await
    }

    /// Adds messages of a caller. When one has a mistake, none is added.
    ///
    /// # Errors
    ///
    /// There is no conversation with this id, or an item has an unknown role or no content that an agent understands.
    pub async fn add_items(&self, id: &str, items: &[Value]) -> Answer<Vec<Value>> {
        let conversation = self.get(id).ok_or_else(|| not_found(id))?;
        let messages = read_items(items)?;
        let _turn = self.turn(id).await;
        let failed = |error| {
            tracing::error!(
                error = agent_framework_core::telemetry::error_name(&error),
                "items were not added"
            );
            let status = http::StatusCode::INTERNAL_SERVER_ERROR;
            Refusal::detail(status, "Failed to add items")
        };
        let before = conversation.messages().await.map_err(&failed)?.len();
        conversation
            .add_messages(&messages)
            .await
            .map_err(&failed)?;
        let added = messages.iter().enumerate().map(|(place, message)| {
            let parts: Vec<Value> = message.contents.iter().filter_map(show_part).collect();
            json!({
                "id": format!("item_{}", before + place),
                "type": "message",
                "role": message.role,
                "content": parts,
                "status": "completed",
            })
        });
        Ok(added.collect())
    }
}

impl Rows {
    fn get(&self, id: &str) -> Option<Conversation> {
        self.by_number.get(self.numbers.get(id)?).cloned()
    }
}

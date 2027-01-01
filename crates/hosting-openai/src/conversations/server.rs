//! Creates, reads and deletes conversations for a caller.

use std::borrow::Cow;
use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{Agents, HostError, HostResult, Owner, new_id};
use serde_json::{Value, json};

use super::{Conversation, ConversationStore};
use crate::items::input_items;
use crate::options::without_instructions;
use crate::page::{Page, deleted, list, metadata};
use crate::responses::{ResponseHead, messages_from_responses_input};

/// The most items that one call can add.
const MOST_ITEMS: usize = 20;

/// The Conversations API without a web framework. A clone uses the same store.
///
/// Give the store also to [`ResponsesServer`](crate::responses::ResponsesServer), so that answers in a conversation write their items.
#[derive(Clone)]
pub struct ConversationsServer {
    store: Arc<dyn ConversationStore>,
    agents: Agents,
    trusts_instructions: bool,
}

impl std::fmt::Debug for ConversationsServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ConversationsServer")
    }
}

/// The error for a conversation that the caller does not have. It is the same one when another person has it.
pub(crate) fn unknown(id: &str) -> HostError {
    HostError::not_found(format!("Conversation '{id}' not found."))
}

impl ConversationsServer {
    /// A server for the conversations of this store.
    #[must_use]
    pub fn new(store: Arc<dyn ConversationStore>) -> Self {
        Self {
            store,
            agents: Agents::new(),
            trusts_instructions: false,
        }
    }

    /// Keeps the items of a caller with the role `system` or `developer`. The default is no: a person who writes to your agent must not
    /// give it instructions, so these items are left out, with a warning in the log. Say yes only when your own program makes the
    /// requests.
    #[must_use]
    pub fn trust_client_instructions(mut self, is_on: bool) -> Self {
        self.trusts_instructions = is_on;
        self
    }

    fn cleaned<'a>(&self, items: &'a Value) -> Cow<'a, Value> {
        if self.trusts_instructions {
            Cow::Borrowed(items)
        } else {
            without_instructions(items)
        }
    }

    /// Also deletes the sessions of these agents, when somebody deletes a conversation.
    #[must_use]
    pub fn with_agents(mut self, agents: Agents) -> Self {
        self.agents = agents;
        self
    }

    async fn get_known(&self, owner: &Owner, id: &str) -> HostResult<Conversation> {
        let found = self.store.get(owner, id).await;
        let found = found.map_err(|error| HostError::from_run(&error))?;
        found.ok_or_else(|| unknown(id))
    }

    /// Creates a conversation, with the first items when the body has some.
    ///
    /// # Errors
    ///
    /// The body has a mistake, or the store failed.
    pub async fn create(&self, owner: &Owner, body: &JsonMap) -> HostResult<Value> {
        let items = self.cleaned(body.get("items").unwrap_or(&Value::Null));
        let items = match &*items {
            Value::Null => Vec::new(),
            Value::Array(items) if items.is_empty() => Vec::new(),
            items => read_items(items)?,
        };
        let new = Conversation {
            id: new_id("conv"),
            created_at: ResponseHead::new("", None).created_at,
            metadata: metadata(body)?,
        };
        let created = self.store.create(owner, &new).await;
        if !created.map_err(|error| HostError::from_run(&error))? {
            return Err(HostError::internal());
        }
        if !items.is_empty() {
            self.keep(owner, &new.id, items).await?;
        }
        Ok(show(&new))
    }

    async fn keep(&self, owner: &Owner, id: &str, items: Vec<Value>) -> HostResult<()> {
        let added = self.store.add(owner, id, items).await;
        if added.map_err(|error| HostError::from_run(&error))? {
            Ok(())
        } else {
            Err(unknown(id))
        }
    }

    /// Reads a conversation.
    ///
    /// # Errors
    ///
    /// The owner has no such conversation, or the store failed.
    pub async fn get(&self, owner: &Owner, id: &str) -> HostResult<Value> {
        Ok(show(&self.get_known(owner, id).await?))
    }

    /// Replaces the notes of a conversation.
    ///
    /// # Errors
    ///
    /// The owner has no such conversation, the body has a mistake, or the store failed.
    pub async fn update(&self, owner: &Owner, id: &str, body: &JsonMap) -> HostResult<Value> {
        let metadata = metadata(body)?;
        let mut conversation = self.get_known(owner, id).await?;
        conversation.metadata = metadata;
        let updated = self.store.update(owner, &conversation).await;
        if updated.map_err(|error| HostError::from_run(&error))? {
            Ok(show(&conversation))
        } else {
            Err(unknown(id))
        }
    }

    /// Deletes a conversation, its items, and the sessions of the agents in it. A run that still works in it fails at its end and leaves
    /// nothing.
    ///
    /// # Errors
    ///
    /// The owner has no such conversation, or a store failed.
    pub async fn delete(&self, owner: &Owner, id: &str) -> HostResult<Value> {
        self.get_known(owner, id).await?;
        let failed = |error| HostError::from_run(&error);
        // The sessions go first: after a failure the caller can still try again.
        self.delete_sessions(owner, id).await?;
        let is_gone = self.store.delete(owner, id).await.map_err(failed)?;
        // A run can save its session between the two. One that saves it later sees that the conversation is gone.
        self.delete_sessions(owner, id).await?;
        if is_gone {
            Ok(deleted("conversation.deleted", id))
        } else {
            Err(unknown(id))
        }
    }

    async fn delete_sessions(&self, owner: &Owner, id: &str) -> HostResult<()> {
        let failed = |error| HostError::from_run(&error);
        for name in self.agents.names() {
            let Some(agent) = self.agents.get(name) else {
                continue;
            };
            let key = agent.key(owner, id).map_err(failed)?;
            agent.session_store().delete(&key).await.map_err(failed)?;
        }
        Ok(())
    }

    /// The conversations of an agent: the ones whose note `agent_id` has its name.
    ///
    /// # Errors
    ///
    /// The name is missing, or the store failed.
    pub async fn of_agent(&self, owner: &Owner, agent_id: Option<&str>) -> HostResult<Value> {
        let agent_id = agent_id.filter(|id| !id.is_empty()).ok_or_else(|| {
            HostError::invalid("agent_id query parameter is required.").with_param("agent_id")
        })?;
        let found = self.store.of_agent(owner, agent_id).await;
        let found = found.map_err(|error| HostError::from_run(&error))?;
        Ok(list(&found.iter().map(show).collect::<Vec<_>>(), false))
    }

    /// Adds items and gives them back with their ids.
    ///
    /// # Errors
    ///
    /// The owner has no such conversation, an item has a mistake, or the store failed.
    pub async fn add_items(&self, owner: &Owner, id: &str, body: &JsonMap) -> HostResult<Value> {
        self.get_known(owner, id).await?;
        let items = read_items(&self.cleaned(body.get("items").unwrap_or(&Value::Null)))?;
        self.keep(owner, id, items.clone()).await?;
        Ok(list(&items, false))
    }

    /// A page of the items.
    ///
    /// # Errors
    ///
    /// The owner has no such conversation, or the store failed.
    pub async fn items(&self, owner: &Owner, id: &str, page: &Page) -> HostResult<Value> {
        let part = self.store.items(owner, id, page).await;
        let part = part.map_err(|error| HostError::from_run(&error))?;
        let part = part.ok_or_else(|| unknown(id))?;
        Ok(list(&part.items, part.has_more))
    }

    /// One item.
    ///
    /// # Errors
    ///
    /// The owner has no such conversation or item, or the store failed.
    pub async fn item(&self, owner: &Owner, id: &str, item_id: &str) -> HostResult<Value> {
        self.get_known(owner, id).await?;
        let item = self.store.item(owner, id, item_id).await;
        let item = item.map_err(|error| HostError::from_run(&error))?;
        item.ok_or_else(|| unknown_item(id, item_id))
    }

    /// Deletes an item from the list, and gives the conversation. The agent can still know it: its session has the messages of older runs.
    ///
    /// # Errors
    ///
    /// The owner has no such conversation or item, or the store failed.
    pub async fn delete_item(&self, owner: &Owner, id: &str, item_id: &str) -> HostResult<Value> {
        let conversation = self.get_known(owner, id).await?;
        let is_gone = self.store.delete_item(owner, id, item_id).await;
        if is_gone.map_err(|error| HostError::from_run(&error))? {
            Ok(show(&conversation))
        } else {
            Err(unknown_item(id, item_id))
        }
    }
}

fn unknown_item(id: &str, item_id: &str) -> HostError {
    HostError::not_found(format!(
        "Item '{item_id}' not found in conversation '{id}'."
    ))
}

fn read_items(items: &Value) -> HostResult<Vec<Value>> {
    let wrong = |text: String| HostError::invalid(text).with_param("items");
    let count = items.as_array().map_or(0, Vec::len);
    if count == 0 {
        return Err(wrong(
            "`items` must be a list with at least one item".to_owned(),
        ));
    }
    if count > MOST_ITEMS {
        return Err(wrong(format!(
            "`items` can have at most {MOST_ITEMS} items"
        )));
    }
    messages_from_responses_input(items)?;
    Ok(input_items(items))
}

fn show(conversation: &Conversation) -> Value {
    json!({
        "id": conversation.id,
        "object": "conversation",
        "created_at": conversation.created_at,
        "metadata": conversation.metadata,
    })
}

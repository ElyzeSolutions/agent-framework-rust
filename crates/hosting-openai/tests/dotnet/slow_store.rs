//! A store for conversations that waits for the test before it writes items.

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_hosting::Owner;
use agent_framework_hosting_openai::conversations::{
    Conversation, ConversationStore, MemoryConversations,
};
use agent_framework_hosting_openai::{Page, Part};
use serde_json::Value;
use tokio::sync::Semaphore;

pub struct SlowStore {
    inner: MemoryConversations,
    /// The test waits here until the write began.
    pub began: Semaphore,
    /// The write waits here for the test.
    pub gate: Semaphore,
    fails: bool,
}

impl SlowStore {
    pub fn new(fails: bool) -> Self {
        Self {
            inner: MemoryConversations::default(),
            began: Semaphore::new(0),
            gate: Semaphore::new(0),
            fails,
        }
    }
}

impl ConversationStore for SlowStore {
    fn create<'a>(
        &'a self,
        owner: &'a Owner,
        new: &'a Conversation,
    ) -> BoxFuture<'a, Result<bool>> {
        self.inner.create(owner, new)
    }

    fn get<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Conversation>>> {
        self.inner.get(owner, id)
    }

    fn update<'a>(
        &'a self,
        owner: &'a Owner,
        changed: &'a Conversation,
    ) -> BoxFuture<'a, Result<bool>> {
        self.inner.update(owner, changed)
    }

    fn delete<'a>(&'a self, owner: &'a Owner, id: &'a str) -> BoxFuture<'a, Result<bool>> {
        self.inner.delete(owner, id)
    }

    fn of_agent<'a>(
        &'a self,
        owner: &'a Owner,
        agent_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Conversation>>> {
        self.inner.of_agent(owner, agent_id)
    }

    fn add<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        items: Vec<Value>,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            self.began.add_permits(1);
            self.gate.acquire().await.unwrap().forget();
            if self.fails {
                return Err(Error::new(
                    ErrorKind::Storage,
                    "the disk of the server is full",
                ));
            }
            self.inner.add(owner, id, items).await
        })
    }

    fn items<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        page: &'a Page,
    ) -> BoxFuture<'a, Result<Option<Part<Value>>>> {
        self.inner.items(owner, id, page)
    }

    fn item<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        item_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>>> {
        self.inner.item(owner, id, item_id)
    }

    fn delete_item<'a>(
        &'a self,
        owner: &'a Owner,
        id: &'a str,
        item_id: &'a str,
    ) -> BoxFuture<'a, Result<bool>> {
        self.inner.delete_item(owner, id, item_id)
    }
}

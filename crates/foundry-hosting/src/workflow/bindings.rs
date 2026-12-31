//! Reads and writes the state of the turns. Each write says which state it knows.

use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result};
use serde::Serialize;
use serde_json::Value;

use super::conflict::of_write;
use super::state::{Head, Record, damaged, wrong_scope};
use crate::hash::sha256;
use crate::store::{StateStore, StateStores, WriteRule};
use crate::{RequestScope, StateItem};

const OUTSIDE: &str = "Cannot write workflow state outside its trusted scope.";

/// A state and its mark in the store.
#[derive(Clone, PartialEq)]
pub(super) struct Marked<T> {
    pub(super) value: T,
    pub(super) etag: String,
}

/// The states of all workflows of one user in one sandbox.
#[derive(Clone)]
pub(super) struct Bindings {
    stores: Arc<dyn StateStores>,
    scope: RequestScope,
}

/// The key of a state. It shows no id of a caller.
pub(super) fn key(kind: &str, id: &str) -> Result<String> {
    if id.is_empty() {
        return Err(damaged(
            "A non-empty workflow state identifier is required.",
        ));
    }
    Ok(format!("{kind}-{}", sha256(id.as_bytes())))
}

fn head_key(lineage_id: &str, conversation_id: Option<&str>) -> Result<String> {
    match conversation_id {
        Some(id) => key("conversation", id),
        None => key("lineage", lineage_id),
    }
}

fn marked<T>(value: T, etag: String, text: &str) -> Result<Marked<T>> {
    if etag.is_empty() {
        return Err(damaged(text));
    }
    Ok(Marked { value, etag })
}

impl Bindings {
    pub(super) const fn new(stores: Arc<dyn StateStores>, scope: RequestScope) -> Self {
        Self { stores, scope }
    }

    pub(super) fn scope_key(&self) -> String {
        self.scope.storage_key()
    }

    async fn open(&self) -> Result<Arc<dyn StateStore>> {
        let name = format!("workflow_bindings/v2/{}", self.scope.storage_key());
        Ok(self.stores.open(&name, self.scope.call_id()).await?)
    }

    async fn get(&self, key: &str) -> Result<Option<StateItem>> {
        let store = self.open().await?;
        Ok(store.get(key, self.scope.call_id()).await?)
    }

    pub(super) async fn response(&self, id: &str) -> Result<Option<Marked<Record>>> {
        let Some(item) = self.get(&key("response", id)?).await? else {
            return Ok(None);
        };
        let text = "Invalid persisted workflow response identity or ETag.";
        let record = Record::read(item.value, &self.scope)?;
        if record.binding.response_id != id {
            return Err(damaged(text));
        }
        marked(record, item.etag, text).map(Some)
    }

    pub(super) async fn head(
        &self,
        lineage_id: &str,
        conversation_id: Option<&str>,
    ) -> Result<Option<Marked<Head>>> {
        let key = head_key(lineage_id, conversation_id)?;
        let Some(item) = self.get(&key).await? else {
            return Ok(None);
        };
        let text = "Invalid persisted workflow head identity or ETag.";
        let head = Head::read(item.value, &self.scope)?;
        let fits = head.conversation_id.as_deref() == conversation_id
            && (conversation_id.is_some() || head.lineage_id == lineage_id);
        if !fits {
            return Err(damaged(text));
        }
        marked(head, item.etag, text).map(Some)
    }

    /// Writes a record over the state with the mark `known`, or a new one.
    pub(super) async fn save_response(
        &self,
        record: Record,
        known: Option<&str>,
    ) -> Result<Marked<Record>> {
        if record.binding.scope_key != self.scope.storage_key() {
            return Err(wrong_scope(OUTSIDE));
        }
        let key = key("response", &record.binding.response_id)?;
        self.write(&key, record, known).await
    }

    pub(super) async fn save_head(&self, head: Head, known: Option<&str>) -> Result<Marked<Head>> {
        let binding = head.binding.as_ref();
        if binding.is_some_and(|binding| binding.scope_key != self.scope.storage_key()) {
            return Err(wrong_scope(OUTSIDE));
        }
        let key = head_key(&head.lineage_id, head.conversation_id.as_deref())?;
        self.write(&key, head, known).await
    }

    pub(super) async fn delete_response(&self, id: &str, known: &str) -> Result<bool> {
        let key = key("response", id)?;
        let store = self.open().await?;
        let deleted = store.delete(&key, Some(known), self.scope.call_id()).await;
        deleted.map_err(of_write)
    }

    async fn write<T: Serialize>(
        &self,
        key: &str,
        value: T,
        known: Option<&str>,
    ) -> Result<Marked<T>> {
        let json: JsonMap = match serde_json::to_value(&value)? {
            Value::Object(json) => json,
            _ => return Err(damaged("A workflow state must be a JSON object.")),
        };
        let rule = known.map_or(WriteRule::New, WriteRule::Same);
        let store = self.open().await?;
        let saved = store.put(key, json, rule, self.scope.call_id()).await;
        let text = "Workflow storage did not acknowledge a conditional write with an ETag.";
        marked(value, saved.map_err(of_write)?, text)
    }
}

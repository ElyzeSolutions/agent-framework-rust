//! What the store keeps about the turns of a workflow. The names are the ones of the Python version.
//!
//! The state decides which answer counts, so reading is strict: each field must be there, and no other one.

use std::collections::BTreeMap;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::RequestScope;

/// The exact checkpoint behind one answer of the workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    pub(super) response_id: String,
    #[serde(deserialize_with = "present")]
    pub(super) checkpoint_id: Option<String>,
    pub(super) lineage_id: String,
    pub(super) workflow_name: String,
    pub(super) graph_hash: String,
    pub(super) scope_key: String,
    #[serde(deserialize_with = "present")]
    pub(super) checkpoint_hash: Option<String>,
    #[serde(deserialize_with = "present")]
    pub(super) conversation_id: Option<String>,
    #[serde(deserialize_with = "present")]
    pub(super) previous_response_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Active,
    Completed,
    Blocked,
}

/// One answer: its checkpoint, and what the caller got.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub(super) binding: Binding,
    pub(super) owner: String,
    pub(super) status: Status,
    #[serde(deserialize_with = "present")]
    pub(super) snapshot: Option<JsonMap>,
    /// The open questions of the checkpoint, by the ids that the caller got for them.
    #[serde(deserialize_with = "present")]
    pub(super) approvals: Option<BTreeMap<String, String>>,
}

/// The newest state of a conversation. Only the request that changes it may go on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Head {
    pub(super) lineage_id: String,
    #[serde(deserialize_with = "present")]
    pub(super) conversation_id: Option<String>,
    /// The last finished answer.
    #[serde(deserialize_with = "present")]
    pub(super) binding: Option<Binding>,
    /// The answer that a request makes now.
    #[serde(deserialize_with = "present")]
    pub(super) response_id: Option<String>,
    /// The request that has the conversation now.
    #[serde(deserialize_with = "present")]
    pub(super) owner: Option<String>,
    pub(super) blocked: bool,
}

/// A field that can be `null` and must be there.
fn present<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::deserialize(deserializer)
}

pub(super) fn damaged(text: &str) -> Error {
    Error::new(ErrorKind::Storage, text)
}

pub(super) fn wrong_scope(text: &str) -> Error {
    Error::new(ErrorKind::IntegrationInvalidAuth, text)
}

/// The text of a parser can have a part of an answer, so it goes nowhere.
fn read<T: DeserializeOwned>(value: JsonMap, text: &str) -> Result<T> {
    serde_json::from_value(Value::Object(value)).map_err(|_| damaged(text))
}

fn is_named(id: Option<&String>) -> bool {
    id.is_none_or(|id| !id.is_empty())
}

impl Binding {
    fn check(&self, scope: &RequestScope) -> Result<()> {
        let texts = [
            &self.response_id,
            &self.lineage_id,
            &self.workflow_name,
            &self.graph_hash,
            &self.scope_key,
        ];
        let ids = [
            &self.checkpoint_id,
            &self.checkpoint_hash,
            &self.conversation_id,
            &self.previous_response_id,
        ];
        if texts.iter().any(|text| text.is_empty()) || !ids.iter().all(|id| is_named(id.as_ref())) {
            return Err(damaged("Invalid persisted workflow binding."));
        }
        if self.checkpoint_id.is_none() != self.checkpoint_hash.is_none() {
            return Err(damaged("Invalid persisted workflow checkpoint identity."));
        }
        if self.scope_key != scope.storage_key() {
            return Err(wrong_scope(
                "The workflow state is not available in this trusted scope.",
            ));
        }
        Ok(())
    }
}

impl Record {
    pub(super) fn read(value: JsonMap, scope: &RequestScope) -> Result<Self> {
        let text = "Invalid persisted workflow response pair.";
        let record: Self = read(value, text)?;
        record.binding.check(scope)?;
        if record.owner.is_empty() {
            return Err(damaged(text));
        }
        let mut approvals = record.approvals.iter().flatten();
        if approvals.any(|(id, request)| id.is_empty() || request.is_empty()) {
            return Err(damaged("Invalid persisted workflow reply authority."));
        }
        let has_pair = record.binding.checkpoint_id.is_some() && record.snapshot.is_some();
        if record.status == Status::Completed && !has_pair {
            return Err(damaged(
                "A completed workflow response requires an exact checkpoint/output pair.",
            ));
        }
        Ok(record)
    }
}

impl Head {
    pub(super) fn read(value: JsonMap, scope: &RequestScope) -> Result<Self> {
        let text = "Invalid persisted workflow head.";
        let head: Self = read(value, text)?;
        let ids = [&head.conversation_id, &head.response_id, &head.owner];
        if head.lineage_id.is_empty() || !ids.iter().all(|id| is_named(id.as_ref())) {
            return Err(damaged(text));
        }
        if head.owner.is_none() != head.response_id.is_none() {
            return Err(damaged("Invalid persisted workflow claim."));
        }
        if let Some(binding) = &head.binding {
            binding.check(scope)?;
            let fits = binding.lineage_id == head.lineage_id
                && binding.conversation_id == head.conversation_id;
            if !fits {
                return Err(damaged("Invalid persisted workflow head binding."));
            }
        }
        Ok(head)
    }

    /// The start of a conversation.
    pub(super) fn new(binding: &Binding) -> Self {
        Self {
            lineage_id: binding.lineage_id.clone(),
            conversation_id: binding.conversation_id.clone(),
            ..Self::default()
        }
    }

    /// The conversation after a finished answer. The next request can take it.
    pub(super) fn finished(binding: &Binding) -> Self {
        Self {
            binding: Some(binding.clone()),
            ..Self::new(binding)
        }
    }

    /// True when the request that makes this answer has the conversation.
    ///
    /// The owner of the record can differ: a process that came back can stop between its two writes. It had not started the workflow
    /// then, so the next one can go on.
    pub(super) fn is_claimed_for(&self, response_id: &str) -> bool {
        self.response_id.as_deref() == Some(response_id) && !self.blocked
    }
}

//! What a caller can choose for a vector store.

use std::fmt;
use std::time::Duration;

use agent_framework_core::ModelCallInfo;
use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};

use crate::names::Names;

/// A store that does not exist yet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewVectorStore {
    /// The name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The ids of its first files.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub file_ids: Vec<String>,
    /// The provider deletes a store that nobody used for this time. Many providers count in whole days.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_after: Option<Duration>,
    /// Values of your program that stay at the store.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub metadata: JsonMap,
}

impl NewVectorStore {
    /// A store with this name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..Self::default()
        }
    }

    /// Puts these files into the store.
    #[must_use]
    pub fn with_files(mut self, ids: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.file_ids.extend(ids.into_iter().map(Into::into));
        self
    }
}

/// A file of the provider that goes into a store.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoreFile {
    /// The id of the file at the provider.
    pub id: String,
    /// Values that a search can filter by.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub attributes: JsonMap,
}

impl StoreFile {
    /// A file without values for a filter.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }
}

/// The options of a request about stores.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StoreOptions {
    /// The most items of a list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    /// Options of one service. They go into the request as they are.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
    /// The run that this request belongs to, with its values, for example headers. It is not in JSON.
    #[serde(skip)]
    pub call: ModelCallInfo,
}

/// An open option can hold a header with a credential, so only the names are shown.
impl fmt::Debug for StoreOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoreOptions")
            .field("limit", &self.limit)
            .field("extra", &Names(&self.extra))
            .finish_non_exhaustive()
    }
}

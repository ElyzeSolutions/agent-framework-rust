//! What a caller can choose for a file.

use std::fmt;

use agent_framework_core::ModelCallInfo;
use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};

use crate::names::Names;

/// The options of a request about files. A client ignores what does not belong to the request.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FileOptions {
    /// The part of the service that keeps the file, for example a container of the code interpreter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// What the file is for, in the words of the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    /// The most files of a list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    /// Options of one service. They go into the request as they are.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
    /// The run that this request belongs to, with its values, for example headers. It is not in JSON.
    #[serde(skip)]
    pub call: ModelCallInfo,
}

impl FileOptions {
    /// Options with this scope.
    pub fn in_scope(scope: impl Into<String>) -> Self {
        Self {
            scope: Some(scope.into()),
            ..Self::default()
        }
    }

    /// Options with this purpose.
    pub fn for_purpose(purpose: impl Into<String>) -> Self {
        Self {
            purpose: Some(purpose.into()),
            ..Self::default()
        }
    }
}

/// An open option can hold a header with a credential, so only the names are shown.
impl fmt::Debug for FileOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileOptions")
            .field("scope", &self.scope)
            .field("purpose", &self.purpose)
            .field("limit", &self.limit)
            .field("extra", &Names(&self.extra))
            .finish_non_exhaustive()
    }
}

//! What the session knows about the files of a person.

use std::collections::BTreeMap;

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};

use crate::Operation;

/// How far a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocumentStatus {
    /// The service still reads the file.
    Analyzing,
    /// The service read the file. The store for search does not have it yet.
    Uploading,
    /// The model can use the file.
    Ready,
    /// The analysis or the upload failed.
    Failed,
}

/// A file of a session. The JSON form is the one of the Python version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentEntry {
    /// How far the file is.
    pub status: DocumentStatus,
    /// The name of the file.
    pub filename: String,
    /// Its media type.
    pub media_type: String,
    /// The analyzer that reads it.
    pub analyzer_id: String,
    /// When the analysis ended.
    pub analyzed_at: Option<String>,
    /// How long the analysis took in the run that brought the file.
    pub analysis_duration_s: Option<f64>,
    /// How long the last upload took.
    pub upload_duration_s: Option<f64>,
    /// The text for the model.
    pub result: Option<String>,
    /// Why the analysis or the upload failed.
    pub error: Option<String>,
    /// The file in the store for search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    /// Values of another version.
    #[serde(flatten)]
    pub other: JsonMap,
}

/// An analysis that was not ready in the run that started it.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Pending {
    #[serde(rename = "continuation_token")]
    pub operation: Operation,
    pub analyzer_id: String,
}

/// The state of a session.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    pub documents: BTreeMap<String, DocumentEntry>,
    #[serde(rename = "_pending_tokens")]
    pub analyses: BTreeMap<String, Pending>,
    #[serde(rename = "_pending_uploads")]
    pub uploads: Vec<(String, DocumentEntry)>,
    #[serde(rename = "_uploaded_file_ids")]
    pub file_ids: Vec<String>,
    #[serde(flatten)]
    pub other: JsonMap,
}

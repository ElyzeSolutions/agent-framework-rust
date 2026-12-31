//! What the session knows about the files of a person.

use std::collections::BTreeMap;

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};

use crate::Operation;

/// How far a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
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
#[non_exhaustive]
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

impl State {
    /// Takes over what another copy of the state changed since `before`. So two runs at once do not undo the work of each other.
    pub(crate) fn take_changes(&mut self, before: &Self, after: Self) {
        for (key, entry) in after.documents {
            if before.documents.get(&key) != Some(&entry) {
                self.documents.insert(key, entry);
            }
        }
        // Work that the other run ended is not open again.
        let is_ended =
            |key: &String| before.analyses.contains_key(key) && !self.analyses.contains_key(key);
        let mut analyses = after.analyses;
        analyses.retain(|key, _| !is_ended(key));
        self.analyses
            .retain(|key, _| !before.analyses.contains_key(key));
        self.analyses.extend(analyses);
        let has = |uploads: &[(String, DocumentEntry)], key: &String| {
            uploads.iter().any(|(other, _)| other == key)
        };
        let mut uploads = after.uploads;
        uploads.retain(|(key, _)| !has(&before.uploads, key) || has(&self.uploads, key));
        self.uploads
            .retain(|(key, _)| !has(&before.uploads, key) && !has(&uploads, key));
        self.uploads.extend(uploads);
        for id in after.file_ids {
            if !self.file_ids.contains(&id) {
                self.file_ids.push(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::State;

    fn state(analyses: &[&str], uploads: &[&str]) -> State {
        let entry = |name: &str| json!({"status": "ready", "filename": name, "media_type": "", "analyzer_id": ""});
        let analyses = analyses.iter().map(|name| {
            let pending = json!({"continuation_token": "op", "analyzer_id": ""});
            ((*name).to_owned(), pending)
        });
        let uploads: Vec<_> = uploads
            .iter()
            .map(|name| json!([name, entry(name)]))
            .collect();
        let analyses = serde_json::Value::from_iter(analyses);
        let state = json!({"_pending_tokens": analyses, "_pending_uploads": uploads});
        serde_json::from_value(state).unwrap()
    }

    /// One run saw `a` and `b`. While it worked, another run ended `a` and began `c`.
    #[test]
    fn work_that_another_run_ended_is_not_open_again() {
        let before = state(&["a", "b"], &["a", "b"]);
        for (after, expected) in [
            (["a", "b"].as_slice(), ["b", "c"].as_slice()),
            (&["a"], &["c"]),
            (&["b", "d"], &["b", "c", "d"]),
        ] {
            let mut now = state(&["b", "c"], &["b", "c"]);
            now.take_changes(&before, state(after, after));
            let analyses: Vec<_> = now.analyses.keys().collect();
            let mut uploads: Vec<_> = now.uploads.iter().map(|(key, _)| key).collect();
            uploads.sort();
            assert_eq!(analyses, expected);
            assert_eq!(uploads, expected);
        }
    }
}

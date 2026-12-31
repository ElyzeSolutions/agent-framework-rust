//! The form of a checkpoint in the container.

use std::fmt::Write as _;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_workflows::WorkflowCheckpoint;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::limits::DOCUMENT_BYTES;
use crate::{DataOwner, exact};

/// The largest id of the service has 1023 bytes.
const LONGEST_ID: usize = 1023;

pub(super) fn failed(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::WorkflowCheckpoint, message)
}

/// The document of a checkpoint. What nobody could read again is refused now, and not when a workflow needs it.
pub(super) fn write(checkpoint: &WorkflowCheckpoint, owner: Option<&DataOwner>) -> Result<JsonMap> {
    let refused = |why: &str| failed(format!("The checkpoint cannot be encoded: {why}"));
    let value = serde_json::to_value(checkpoint)
        .map_err(|error| refused(&error.to_string()).with_source(error))?;
    let exact = exact::note(&value).ok_or_else(|| {
        let deepest = exact::DEEPEST;
        refused(&format!(
            "a value has more than {deepest} lists and objects inside of each other."
        ))
    })?;
    let Value::Object(mut document) = value else {
        return Err(refused("it is no JSON object."));
    };
    let id = document_id(&checkpoint.workflow_name, &checkpoint.checkpoint_id);
    document.insert("id".into(), id.into());
    if !exact.is_empty() {
        document.insert(exact::FIELD.into(), exact.into());
    }
    if let Some(owner) = owner {
        owner.write_to(&mut document);
    }
    let bytes = serde_json::to_vec(&document)?.len();
    if bytes > DOCUMENT_BYTES {
        let text = format!(
            "it has {bytes} bytes, and a document in Azure Cosmos DB can have {DOCUMENT_BYTES}. Keep large values in another place, \
             and only their names in the state."
        );
        return Err(refused(&text));
    }
    Ok(document)
}

/// The id that the Python version uses. The service does not take all characters. Then a hash is the id: nothing reads the names out of
/// it.
fn document_id(workflow_name: &str, checkpoint_id: &str) -> String {
    let id = format!("{workflow_name}_{checkpoint_id}");
    let is_odd = |letter: char| matches!(letter, '/' | '\\' | '?' | '#') || letter.is_control();
    if id.len() <= LONGEST_ID && !id.contains(is_odd) && !id.ends_with(' ') {
        return id;
    }
    let mut hash = Sha256::new();
    hash.update((workflow_name.len() as u64).to_be_bytes());
    hash.update(id.as_bytes());
    let mut id = "sha256-".to_owned();
    for byte in hash.finalize() {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

/// The checkpoint in a document.
pub(super) fn read(mut document: Value) -> Result<WorkflowCheckpoint> {
    let exact = document
        .as_object_mut()
        .and_then(|map| map.remove(exact::FIELD));
    if let Some(exact) = &exact {
        exact::bring_back(&mut document, exact);
    }
    // The other fields of the document are no part of a checkpoint, and its reader leaves them out.
    serde_json::from_value(document).map_err(|error| {
        failed("A document in Azure Cosmos DB is no checkpoint that this version can read.")
            .with_source(error)
    })
}

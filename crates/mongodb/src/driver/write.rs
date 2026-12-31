//! Writes many documents.

use agent_framework_types::Result;
use agent_framework_vectors::store::partly_written;
use mongodb::Database;
use mongodb::bson::raw::{RawArrayBuf, RawBson, RawDocumentBuf};
use mongodb::bson::{Bson, Document, rawdoc, serialize_to_document};

use super::{Encoded, MongoError};

/// A command is one BSON document. The server takes 16 KiB more than 16 MiB for it, and one record can need nearly all of that.
const BYTES_AT_ONCE: usize = 15 * 1024 * 1024;

/// How to write.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Writes {
    /// Stop at the first record that fails. Without it the server tries all records of a command, in any order.
    pub ordered: bool,
    /// Do not check the rules of the collection for its documents. `None`: the server decides.
    pub bypass_document_validation: Option<bool>,
    /// The most records in one command.
    pub at_once: usize,
}

impl Writes {
    /// In order, with so many records in one command.
    #[must_use]
    pub fn new(at_once: usize) -> Self {
        Self {
            ordered: true,
            bypass_document_validation: None,
            at_once,
        }
    }
}

/// Repeats a command one time when the server changes its role or the connection breaks. Only for a command that can come two times.
pub(super) async fn twice<T, F>(command: impl Fn() -> F) -> Result<T, MongoError>
where
    F: Future<Output = Result<T, MongoError>>,
{
    match command().await {
        Err(error) if error.is_passing() => command().await,
        result => result,
    }
}

/// The parts of a batch. Each one fits in a command.
fn parts(documents: &[Encoded], at_once: usize) -> Vec<&[Encoded]> {
    let mut parts = Vec::new();
    let (mut start, mut bytes) = (0, 0);
    for (index, document) in documents.iter().enumerate() {
        let size = document.document.as_bytes().len() + 64;
        if index > start && (bytes + size > BYTES_AT_ONCE || index - start >= at_once) {
            parts.extend(documents.get(start..index));
            (start, bytes) = (index, 0);
        }
        bytes += size;
    }
    parts.extend(documents.get(start..));
    parts
}

/// What a number of the answer says.
fn number(value: Option<&Bson>) -> Option<i64> {
    match value? {
        Bson::Int32(number) => Some((*number).into()),
        Bson::Int64(number) => Some(*number),
        _ => None,
    }
}

fn code(error: &Document) -> i32 {
    let code = number(error.get("code")).and_then(|code| i32::try_from(code).ok());
    code.unwrap_or_default()
}

/// The server answers `ok` also when it refused some records. Gives the error and the number of records that it wrote in this part.
fn refused(
    store: &str,
    answer: &Document,
    count: usize,
    ordered: bool,
) -> Option<(MongoError, usize)> {
    let errors = answer.get_array("writeErrors").ok();
    let first = errors.and_then(|errors| Some((errors.len(), errors.first()?.as_document()?)));
    if let Some((failed, first)) = first {
        let written = if ordered {
            let index = number(first.get("index")).and_then(|index| usize::try_from(index).ok());
            index.unwrap_or_default().min(count)
        } else {
            count.saturating_sub(failed)
        };
        let name = first.get_str("codeName").unwrap_or_default();
        return Some((MongoError::of_code(store, code(first), name), written));
    }
    let error = answer.get_document("writeConcernError").ok()?;
    Some((MongoError::unconfirmed(store, code(error)), count))
}

/// The write concern of the program. The driver does not add it to a command of ours.
fn write_concern(database: &Database) -> Option<RawDocumentBuf> {
    let concern = serialize_to_document(database.write_concern()?).ok()?;
    let concern = concern
        .into_iter()
        .filter(|(_, value)| *value != Bson::Null);
    let concern: Document = concern.collect();
    let is_set = !concern.is_empty();
    is_set
        .then(|| RawDocumentBuf::try_from(&concern).ok())
        .flatten()
}

/// Writes each document as a whole: a new one, or in place of the one with the same `_id`.
///
/// The driver has no command for many replacements on a server before version 8, so this makes the command `update` itself. A command can
/// come two times, because a replacement gives the same document again.
///
/// # Errors
///
/// The server refused a record. The text says how many records are written.
pub async fn replace_all(
    store: &str,
    database: &Database,
    collection: &str,
    documents: &[Encoded],
    writes: Writes,
) -> Result<()> {
    let concern = write_concern(database);
    let mut written = 0;
    for part in parts(documents, writes.at_once) {
        let command = command(collection, part, writes, concern.clone()).map_err(|error| {
            MongoError::of_driver(store, mongodb::error::ErrorKind::Bson(error).into())
        })?;
        let answer = twice(|| async {
            let answer = database.run_raw_command(command.clone()).await;
            answer.map_err(|error| MongoError::of_driver(store, error))
        });
        let failed = |error: MongoError, written| {
            Err(partly_written(error.into(), written, documents.len()))
        };
        match answer.await {
            Ok(answer) => {
                if let Some((error, more)) = refused(store, &answer, part.len(), writes.ordered) {
                    return failed(error, written + more);
                }
            }
            Err(error) => return failed(error, written),
        }
        written += part.len();
    }
    Ok(())
}

fn command(
    collection: &str,
    part: &[Encoded],
    writes: Writes,
    concern: Option<RawDocumentBuf>,
) -> Result<RawDocumentBuf, mongodb::bson::error::Error> {
    let mut updates = RawArrayBuf::new();
    for record in part {
        let id = RawBson::try_from(record.id.clone())?;
        updates.push(rawdoc! {
            "q": { "_id": id },
            "u": record.document.clone(),
            "upsert": true,
        });
    }
    let mut command = rawdoc! {
        "update": collection,
        "updates": updates,
        "ordered": writes.ordered,
    };
    if let Some(bypass) = writes.bypass_document_validation {
        command.append(
            mongodb::bson::raw::cstr!("bypassDocumentValidation"),
            bypass,
        );
    }
    if let Some(concern) = concern {
        command.append(mongodb::bson::raw::cstr!("writeConcern"), concern);
    }
    Ok(command)
}

//! The file of a history: one message in JSON for each line.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind as IoKind, Read, Write};
use std::path::Path;

use agent_framework_core::stored_json;
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use serde_json::Value;

use super::overlap::{new_messages, new_messages_of_visible};
use crate::files::{failed, json};

/// Reads all messages. A missing file has none.
///
/// A line that cannot be read is an error: a message that is silently missing can be the result of a tool that ran.
pub(super) fn read(path: &Path) -> Result<Vec<Message>> {
    messages_of(&bytes_of(path)?, path)
}

/// Adds the messages that the file does not have. After an error the file is as before.
///
/// With `skip_excluded` the callers of the history do not see the messages that compaction took out.
pub(super) fn append(path: &Path, messages: &[Message], skip_excluded: bool) -> Result<()> {
    let old = bytes_of(path)?;
    let stored = messages_of(&old, path)?;
    let mut lines = Vec::new();
    if old.last().is_some_and(|last| *last != b'\n') {
        lines.push(b'\n');
    }
    let new = if skip_excluded {
        new_messages_of_visible(&stored, messages)
    } else {
        new_messages(&stored, messages)
    };
    for message in new {
        lines.extend(json::write(&stored_json(message)?)?);
        lines.push(b'\n');
    }
    if new.is_empty() {
        return Ok(());
    }
    let failed = |error| failed("write the history", path, error);
    let mut options = OpenOptions::new();
    let mut file = options
        .create(true)
        .append(true)
        .open(path)
        .map_err(failed)?;
    file.write_all(&lines).map_err(|error| {
        cut(path, old.len());
        failed(error)
    })
}

/// Removes a part of a line that a failed write left. When this fails too, the next read reports the line.
///
/// Windows does not cut a file that was opened to add something, so it is opened again.
fn cut(path: &Path, length: usize) {
    let file = OpenOptions::new().write(true).open(path);
    if let (Ok(file), Ok(length)) = (file, u64::try_from(length)) {
        let _ = file.set_len(length);
    }
}

fn bytes_of(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let read = File::open(path).and_then(|mut file| file.read_to_end(&mut bytes));
    match read {
        Err(error) if error.kind() != IoKind::NotFound => {
            Err(failed("read the history", path, error))
        }
        _ => Ok(bytes),
    }
}

fn messages_of(bytes: &[u8], path: &Path) -> Result<Vec<Message>> {
    let lines = bytes.split(|byte| *byte == b'\n').enumerate();
    lines
        .map(|(index, line)| (index + 1, line.trim_ascii()))
        .filter(|(_, line)| !line.is_empty())
        .map(|(number, line)| message_of(line).map_err(|missing| missing.at(number, path)))
        .collect()
}

/// What a line of a file is not.
enum Missing {
    Json(serde_json::Error),
    Mapping,
    Message(serde_json::Error),
}

fn message_of(line: &[u8]) -> Result<Message, Missing> {
    let value: Value = json::read(line).map_err(Missing::Json)?;
    if !value.is_object() {
        return Err(Missing::Mapping);
    }
    serde_json::from_value(value).map_err(Missing::Message)
}

impl Missing {
    fn at(self, number: usize, path: &Path) -> Error {
        let path = path.display();
        let error = |text| Error::new(ErrorKind::Storage, text);
        match self {
            Self::Json(cause) => error(format!(
                "Failed to deserialize history line {number} from '{path}'."
            ))
            .with_source(cause),
            Self::Mapping => error(format!(
                "History record {number} in '{path}' did not deserialize to a mapping."
            )),
            Self::Message(cause) => error(format!(
                "History record {number} in '{path}' is not a valid Message payload."
            ))
            .with_source(cause),
        }
    }
}

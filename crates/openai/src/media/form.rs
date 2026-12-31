//! A body with files: `multipart/form-data`.

use agent_framework_core::types::JsonMap;
use agent_framework_media::FileData;
use serde_json::Value;
use uuid::Uuid;

/// Writes the parts one after the other.
pub(super) struct Form {
    /// It is random, so no file has it inside.
    boundary: String,
    body: Vec<u8>,
}

impl Form {
    pub(super) fn new() -> Self {
        Self {
            boundary: format!("agent-framework-{}", Uuid::new_v4().simple()),
            body: Vec::new(),
        }
    }

    /// A form with these fields.
    pub(super) fn of(fields: &JsonMap) -> Self {
        let mut form = Self::new();
        for (name, value) in fields {
            form.field(name, value);
        }
        form
    }

    /// Writes a field. A list has one part for each value, and `null` has none.
    pub(super) fn field(&mut self, name: &str, value: &Value) {
        match value {
            Value::Null => {}
            Value::String(text) => self.text(name, text),
            Value::Array(values) => {
                let name = format!("{}[]", name.trim_end_matches("[]"));
                for value in values {
                    match value {
                        Value::String(text) => self.text(&name, text),
                        other => self.text(&name, &other.to_string()),
                    }
                }
            }
            other => self.text(name, &other.to_string()),
        }
    }

    fn text(&mut self, name: &str, text: &str) {
        self.head(&format!("name=\"{}\"", escaped(name)), None);
        self.body.extend_from_slice(text.as_bytes());
        self.body.extend_from_slice(b"\r\n");
    }

    /// Writes a file. The service reads the kind of the file from the ending of `file_name`.
    pub(super) fn file(&mut self, name: &str, file_name: &str, file: &FileData) {
        let names = format!(
            "name=\"{}\"; filename=\"{}\"",
            escaped(name),
            escaped(file_name)
        );
        let media_type = file.media_type.as_deref().filter(|name| is_header(name));
        let media_type = media_type.unwrap_or("application/octet-stream");
        self.body.reserve(file.bytes.len() + 512);
        self.head(&names, Some(media_type));
        self.body.extend_from_slice(&file.bytes);
        self.body.extend_from_slice(b"\r\n");
    }

    fn head(&mut self, names: &str, media_type: Option<&str>) {
        let kind = media_type.map(|kind| format!("Content-Type: {kind}\r\n"));
        let head = format!(
            "--{}\r\nContent-Disposition: form-data; {names}\r\n{}\r\n",
            self.boundary,
            kind.unwrap_or_default()
        );
        self.body.extend_from_slice(head.as_bytes());
    }

    /// The media type and the body.
    pub(super) fn finish(mut self) -> (String, Vec<u8>) {
        let end = format!("--{}--\r\n", self.boundary);
        self.body.extend_from_slice(end.as_bytes());
        let kind = format!("multipart/form-data; boundary={}", self.boundary);
        (kind, self.body)
    }
}

/// A name can come from a person. It must not start a new line or end its quotes. Browsers write these letters in the same way.
fn escaped(name: &str) -> String {
    let name = name.replace('\r', "%0D").replace('\n', "%0A");
    name.replace('"', "%22")
}

fn is_header(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| (b' '..=b'~').contains(&byte))
}

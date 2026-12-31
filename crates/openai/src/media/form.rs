//! Puts options and files into a form.

use agent_framework_core::types::JsonMap;
use agent_framework_media::FileData;
use agent_framework_transport::Form;
use serde_json::Value;

/// A form with these fields. A list has one part for each value, and `null` has none.
pub(super) fn of(fields: &JsonMap) -> Form {
    let mut form = Form::new();
    for (name, value) in fields {
        match value {
            Value::Null => {}
            Value::Array(values) => {
                let name = format!("{}[]", name.trim_end_matches("[]"));
                for value in values {
                    add(&mut form, &name, value);
                }
            }
            value => add(&mut form, name, value),
        }
    }
    form
}

fn add(form: &mut Form, name: &str, value: &Value) {
    match value {
        Value::String(text) => form.text(name, text),
        other => form.text(name, &other.to_string()),
    }
}

/// Adds a file. The service reads the kind of the file from the ending of `file_name`.
pub(super) fn add_file(form: &mut Form, name: &str, file_name: &str, file: &FileData) {
    form.file(name, file_name, file.media_type.as_deref(), &file.bytes);
}

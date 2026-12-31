//! Old forms of the field `resume`.

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Deserializer, de};
use serde_json::Value;

use super::ResumeEntry;
use crate::json::{first, text_of};

/// Names in an entry that are not a part of the answer.
const NOT_PAYLOAD: [&str; 6] = [
    "id",
    "interruptId",
    "interrupt_id",
    "toolCallId",
    "type",
    "status",
];

/// Reads `resume`: a list of entries, an object around it, or one entry alone.
pub(super) fn read_resume<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<ResumeEntry>>, D::Error> {
    let value = match Option::<Value>::deserialize(deserializer)? {
        None => return Ok(None),
        Some(Value::Object(mut fields)) => {
            if let Some(inner) = fields
                .remove("interrupts")
                .or_else(|| fields.remove("interrupt"))
            {
                inner
            } else if ["interruptId", "interrupt_id", "id", "toolCallId"]
                .iter()
                .any(|name| fields.contains_key(*name))
            {
                Value::Array(vec![Value::Object(fields)])
            } else {
                return Err(de::Error::custom("`resume` is not a list of answers"));
            }
        }
        Some(value) => value,
    };
    let Value::Array(entries) = value else {
        return Err(de::Error::custom("`resume` is not a list of answers"));
    };
    entries
        .into_iter()
        .map(|entry| serde_json::from_value(canonical(entry)).map_err(de::Error::custom))
        .collect::<Result<_, _>>()
        .map(Some)
}

fn canonical(entry: Value) -> Value {
    let Value::Object(fields) = entry else {
        return entry;
    };
    let names = ["interruptId", "interrupt_id", "id", "toolCallId"];
    let Some(id) = first(&fields, &names).map(text_of) else {
        return Value::Object(fields);
    };
    let mut entry = JsonMap::from_iter([("interruptId".to_owned(), Value::from(id))]);
    let status = fields.get("status").cloned();
    entry.insert(
        "status".to_owned(),
        status.unwrap_or_else(|| "resolved".into()),
    );
    let payload = entry_payload(fields);
    if !payload.is_null() {
        entry.insert("payload".to_owned(), payload);
    }
    Value::Object(entry)
}

/// The answer in an entry: `payload`, `value`, `response`, or all other fields.
pub(crate) fn entry_payload(mut fields: JsonMap) -> Value {
    for name in ["payload", "value", "response"] {
        if let Some(payload) = fields.remove(name) {
            return payload;
        }
    }
    fields.retain(|name, _| !NOT_PAYLOAD.contains(&name.as_str()));
    Value::Object(fields)
}

/// The same for an entry that somebody else keeps.
pub(crate) fn payload_of(fields: &JsonMap) -> Value {
    entry_payload(fields.clone())
}

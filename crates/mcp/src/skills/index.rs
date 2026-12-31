//! The list of the skills of a server, in the form of Agent Skills Discovery 0.2.0.

use serde_json::Value;

use super::reason::Reason;

#[derive(Default)]
pub(super) struct Index(Vec<Entry>);

/// One line of the list. A field that is missing, blank or no text is `None`.
pub(super) struct Entry {
    kind: String,
    pub(super) name: Option<String>,
    pub(super) description: Option<String>,
    pub(super) url: Option<String>,
    /// As the server wrote it, because a wrong value must not count as "no value".
    pub(super) digest: Option<Value>,
}

impl Index {
    pub(super) fn parse(text: &str) -> Result<Self, Reason> {
        let index: Value = serde_json::from_str(text)
            .map_err(|error| Reason::new("it is no valid JSON").with(error))?;
        let Value::Object(index) = index else {
            return Err("it must be a JSON object".into());
        };
        let skills = index.get("skills").and_then(Value::as_array);
        let entries = skills.into_iter().flatten().filter_map(Entry::of);
        Ok(Self(entries.collect()))
    }

    pub(super) fn of_type(&self, kind: &'static str) -> impl Iterator<Item = &Entry> {
        self.0.iter().filter(move |entry| entry.kind == kind)
    }
}

impl Entry {
    fn of(entry: &Value) -> Option<Self> {
        let entry = entry.as_object()?;
        let text = |key: &str| {
            let text = entry.get(key).and_then(Value::as_str)?;
            (!text.trim().is_empty()).then(|| text.to_owned())
        };
        let digest = entry.get("digest").filter(|digest| !digest.is_null());
        Some(Self {
            kind: text("type").unwrap_or_default().trim().to_lowercase(),
            name: text("name"),
            description: text("description"),
            url: text("url"),
            digest: digest.cloned(),
        })
    }
}

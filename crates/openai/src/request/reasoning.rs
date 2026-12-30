//! Reasoning of earlier answers. The service takes it back only with its encrypted form.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Content, ReasoningContent};
use serde_json::Value;

use super::Dialect;
use super::item::{Item, fact, is_set, not_empty};

/// The reasoning items that can go back. All contents with the same id are one item.
pub(super) struct Reasoning<'a> {
    items: HashMap<&'a str, Value>,
    sent: HashSet<&'a str>,
}

impl<'a> Reasoning<'a> {
    pub(super) fn none() -> Self {
        Self {
            items: HashMap::new(),
            sent: HashSet::new(),
        }
    }

    pub(super) fn collect(
        contents: impl Iterator<Item = &'a Content>,
        dialect: &dyn Dialect,
    ) -> Self {
        let mut groups: HashMap<&str, Vec<&Content>> = HashMap::new();
        for content in contents {
            let id = content.as_reasoning().and_then(|body| body.id.as_deref());
            if let Some(id) = not_empty(id) {
                groups.entry(id).or_default().push(content);
            }
        }
        let items = groups
            .into_iter()
            .filter_map(|(id, parts)| Some((id, item(id, &parts, dialect)?)))
            .collect();
        Self {
            items,
            sent: HashSet::new(),
        }
    }

    pub(super) fn has(&self, id: &str) -> bool {
        self.items.contains_key(id)
    }

    /// Gives the item at the first place of its id.
    pub(super) fn take(&mut self, id: &'a str) -> Option<Value> {
        if !self.sent.insert(id) {
            return None;
        }
        self.items.remove(id)
    }
}

fn encrypted(content: &Content, body: &ReasoningContent) -> Option<Value> {
    let own = not_empty(body.protected_data.as_deref()).map(Value::from);
    own.or_else(|| {
        let old = content.additional_properties.get("encrypted_content");
        old.filter(|value| is_set(value)).cloned()
    })
}

fn item(id: &str, parts: &[&Content], dialect: &dyn Dialect) -> Option<Value> {
    let bodies = || {
        parts
            .iter()
            .filter_map(|part| part.as_reasoning().map(|body| (*part, body)))
    };
    let Some(encrypted) = bodies().find_map(|(part, body)| encrypted(part, body)) else {
        return dialect.reasoning_item(id, parts).map(Value::Object);
    };
    let (mut status, mut summary, mut content) = (None, Vec::new(), Vec::new());
    for (part, body) in bodies() {
        let properties = &part.additional_properties;
        let own = not_empty(body.status.as_deref()).map(Value::from);
        let old = || properties.get("status").filter(|value| is_set(value));
        status = own.or_else(|| old().cloned()).or(status);
        let text = not_empty(body.text.as_deref());
        // `true` says that the text is the reasoning itself. A text is the reasoning, and the text of the content is its summary.
        let mark = fact(properties, "reasoning_text", "reasoning_text").filter(|mark| is_set(mark));
        match mark {
            Some(Value::Bool(_)) => {
                content.extend(text.map(|text| part_of("reasoning_text", text)));
            }
            Some(Value::String(text)) => content.push(part_of("reasoning_text", text)),
            Some(_) => {}
            None => summary.extend(text.map(|text| part_of("summary_text", text))),
        }
    }
    let item = Item::new("reasoning")
        .with("id", id)
        .with("summary", summary)
        .with("encrypted_content", encrypted)
        .maybe("status", status)
        .maybe("content", (!content.is_empty()).then_some(content));
    Some(item.into())
}

fn part_of(kind: &str, text: &str) -> Value {
    Item::new(kind).with("text", text).into()
}

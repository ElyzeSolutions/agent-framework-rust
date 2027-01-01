//! The reasoning of a streamed answer: which parts of an item are out already.

use std::collections::HashMap;
use std::sync::Arc;

use agent_framework_core::types::{Content, MergeMode};
use serde_json::Value;

use super::json::Fields;
use super::text::{Thought, ended_reasoning, started_reasoning, thought};

/// Keeps the letters of each part. An item has all of them again at its end, and some services send them only there.
#[derive(Default)]
pub(super) struct Thoughts(HashMap<(String, Thought, i64), String>);

impl Thoughts {
    /// A reasoning starts. Some services send its text with the start.
    pub(super) fn started(&mut self, event: &Value, item: &Arc<Value>) -> Vec<Content> {
        for (index, part) in (0..).zip(item.list("content")) {
            let text = text_of(part).unwrap_or_default();
            let place = (Thought::Full, index);
            self.add(event, item.filled("id"), place, text, MergeMode::Append);
        }
        started_reasoning(item)
    }

    /// The next letters of a part, or all of them.
    pub(super) fn piece(&mut self, event: &Value, kind: Thought, text: &str, mode: MergeMode) {
        let index = event.number(kind.index_name()).unwrap_or_default();
        self.add(event, event.filled("item_id"), (kind, index), text, mode);
    }

    /// A reasoning ends. Gives the parts that a reader does not have, and the signature.
    pub(super) fn ended(&self, event: &Value, item: &Arc<Value>) -> Vec<Content> {
        let mut contents = Vec::new();
        let id = item.filled("id");
        for (kind, name) in [(Thought::Full, "content"), (Thought::Summary, "summary")] {
            for (index, part) in (0..).zip(item.list(name)) {
                let Some(text) = text_of(part).filter(|text| !text.is_empty()) else {
                    continue;
                };
                let mut keys = names(event, id).map(|name| (name, kind, index));
                let seen = keys.find_map(|key| self.0.get(&key));
                let mode = match seen.map(String::as_str) {
                    None | Some("") => MergeMode::Append,
                    Some(seen) if seen == text => continue,
                    Some(_) => MergeMode::Replace,
                };
                // Without an id, a replacement would take the text of another part away.
                if mode == MergeMode::Append || id.is_some() {
                    let mut content = thought(item, part, kind, index).with_merge_mode(mode);
                    // The signature belongs to the item. It comes one time, after the texts.
                    if let Some(body) = content.as_reasoning_mut() {
                        body.protected_data = None;
                    }
                    contents.push(content);
                }
            }
        }
        contents.extend(ended_reasoning(item));
        contents
    }

    fn add(
        &mut self,
        event: &Value,
        id: Option<&str>,
        (kind, index): (Thought, i64),
        text: &str,
        mode: MergeMode,
    ) {
        for name in names(event, id) {
            let seen = self.0.entry((name, kind, index)).or_default();
            if mode == MergeMode::Replace {
                seen.clear();
            }
            seen.push_str(text);
        }
    }
}

fn text_of(part: &Value) -> Option<&str> {
    part.as_str().or_else(|| part.text("text"))
}

/// The names of an item: its id, and its place in the answer. A service can leave one of them out.
fn names(event: &Value, id: Option<&str>) -> impl Iterator<Item = String> {
    let place = event.number("output_index").map(|it| format!("\0{it}"));
    id.map(str::to_owned).into_iter().chain(place)
}

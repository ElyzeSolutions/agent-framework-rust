//! Turns the updates of an agent into text that only grows.

use agent_framework_core::types::{
    AgentResponseUpdate, Content, ContentKind, Error, ErrorKind, MergeMode, Result, Role,
    get_property,
};
use serde_json::Value;

/// A caller only gets text to add at the end, but an agent can also send the whole text again. This finds what is new.
///
/// It keeps the text of one message. The work grows with the length of the updates, not with the length of the text before them.
#[derive(Debug, Default)]
pub(crate) struct Projection {
    /// The text of the message so far.
    text: String,
    /// The last run in it.
    run: Option<Run>,
    message_id: Option<String>,
    author: Option<String>,
    role: Option<Role>,
}

/// Neighbor texts of one kind.
#[derive(Debug)]
struct Run {
    /// Where it starts in the text. It goes on until the end.
    start: usize,
    /// An answer and a refusal are different kinds.
    kind: Option<Value>,
}

fn kind_of(content: &Content) -> Option<&Value> {
    get_property(&content.additional_properties, "core", "model_output_kind")
}

/// Neighbor texts of one kind in one update, or another part, for example a call, which ends a run.
enum Group<'a> {
    Texts(Option<&'a Value>, Vec<&'a Content>),
    Other,
}

fn groups(contents: &[Content]) -> Vec<Group<'_>> {
    let mut groups: Vec<Group<'_>> = Vec::new();
    for content in contents {
        match &content.kind {
            ContentKind::Usage(_) => {}
            ContentKind::Text(_) => {
                let kind = kind_of(content);
                match groups.last_mut() {
                    Some(Group::Texts(known, texts)) if *known == kind => texts.push(content),
                    _ => groups.push(Group::Texts(kind, vec![content])),
                }
            }
            _ => groups.push(Group::Other),
        }
    }
    groups
}

fn is_whole(content: &Content) -> bool {
    content.merge_mode == Some(MergeMode::Replace)
}

/// The text of neighbor parts. A whole text takes the place of the parts before it.
fn joined(texts: &[&Content]) -> String {
    let start = texts.iter().rposition(|text| is_whole(text)).unwrap_or(0);
    let texts = texts.iter().skip(start);
    texts.filter_map(|text| text.as_text()).collect()
}

/// The part of `new` after `old`.
fn rest<'a>(new: &'a str, old: &str) -> Result<&'a str> {
    new.strip_prefix(old).ok_or_else(|| {
        let text = "Cannot project a divergent replacement text snapshot onto an append-only Invocations stream.";
        Error::new(ErrorKind::AgentInvalidResponse, text)
    })
}

impl Projection {
    /// The new text of this update. It can be empty.
    ///
    /// # Errors
    ///
    /// The update takes back text that the caller has already.
    pub(crate) fn add(&mut self, update: &AgentResponseUpdate) -> Result<String> {
        self.follow_message(update);
        if update.merge_mode == Some(MergeMode::Replace) {
            return self.replace_message(&update.contents);
        }
        let before = self.text.len();
        for group in groups(&update.contents) {
            let Group::Texts(kind, texts) = group else {
                self.run = None;
                continue;
            };
            let same = self.run.as_ref().filter(|run| run.kind.as_ref() == kind);
            let start = same.map_or(self.text.len(), |run| run.start);
            if same.is_none() {
                let kind = kind.cloned();
                self.run = Some(Run { start, kind });
            }
            let new = joined(&texts);
            if texts.iter().any(|text| is_whole(text)) {
                let old = self.text.get(start..).unwrap_or_default();
                let new = rest(&new, old)?.to_owned();
                self.text.push_str(&new);
            } else {
                self.text.push_str(&new);
            }
        }
        Ok(self.text.get(before..).unwrap_or_default().to_owned())
    }

    /// The update has the whole message.
    fn replace_message(&mut self, contents: &[Content]) -> Result<String> {
        let mut whole = String::new();
        let mut last = None;
        for group in groups(contents) {
            last = match group {
                Group::Other => None,
                Group::Texts(kind, texts) => {
                    let start = whole.len();
                    whole.push_str(&joined(&texts));
                    let kind = kind.cloned();
                    Some(Run { start, kind })
                }
            };
        }
        let new = rest(&whole, &self.text)?.to_owned();
        self.text = whole;
        self.run = last;
        Ok(new)
    }

    /// A new id, author or role starts a new message. A name that comes late does not.
    fn follow_message(&mut self, update: &AgentResponseUpdate) {
        let differs = |new: &Option<String>, old: &Option<String>| {
            let (new, old) = (new.as_deref(), old.as_deref());
            let (new, old) = (new.unwrap_or_default(), old.unwrap_or_default());
            !new.is_empty() && !old.is_empty() && new != old
        };
        let role = self.role.as_ref().unwrap_or(&Role::ASSISTANT);
        let is_new = differs(&update.message_id, &self.message_id)
            || differs(&update.author_name, &self.author)
            || update.role.as_ref().is_some_and(|new| new != role);
        if is_new {
            *self = Self::default();
        }
        if update.message_id.as_ref().is_some_and(|id| !id.is_empty()) {
            self.message_id.clone_from(&update.message_id);
        }
        if update.author_name.is_some() {
            self.author.clone_from(&update.author_name);
        }
        if update.role.is_some() {
            self.role.clone_from(&update.role);
        }
    }
}

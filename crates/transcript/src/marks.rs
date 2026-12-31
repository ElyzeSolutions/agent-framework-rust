//! What compaction and the program know about one message, and its form in JSON.
//!
//! In memory the marks live beside the message. In JSON they are keys in the open properties of the message, so a stored history
//! keeps them: `_group`, `_excluded` and `_exclude_reason` as in Python, and `_pinned`, `_turn` and `_cache_point`.

use std::borrow::Cow;

use agent_framework_types::JsonMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const GROUP: &str = "_group";
const EXCLUDED: &str = "_excluded";
const REASON: &str = "_exclude_reason";
const PINNED: &str = "_pinned";
const TURN: &str = "_turn";
const CACHE_POINT: &str = "_cache_point";
/// Counts with another basis were made from another text. They do not count any more.
const TOKEN_BASIS: u64 = 2;

/// The marks of one message.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Marks {
    /// The group of the message. Compaction sets it.
    pub group: Option<GroupMark>,
    /// The model does not see the message.
    pub excluded: bool,
    /// Why. The text can stay after the message is visible again.
    pub exclude_reason: Option<Cow<'static, str>>,
    /// The program needs the message in each request: no strategy may hide it or its group.
    pub pinned: bool,
    /// The turn of the message: the same id for a request of a person and all that follows it until the answer.
    pub turn: Option<String>,
    /// The requests stay the same up to the end of this message, so a service can keep this part in its cache.
    pub cache_point: bool,
}

/// What a group of messages is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GroupKind {
    /// Instructions.
    System,
    /// One message of a person.
    User,
    /// A text of the model.
    AssistantText,
    /// Calls with their reasoning and their results.
    ToolCall,
}

/// The place of a message in a group. Messages of one group stay together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupMark {
    /// The id of the group.
    pub id: String,
    /// What the group is.
    pub kind: GroupKind,
    /// The number of the group, from 0.
    pub index: usize,
    /// The group has reasoning.
    pub has_reasoning: bool,
    /// The tokens of this one message.
    #[serde(default)]
    pub token_count: Option<u64>,
    #[serde(default)]
    token_count_basis: Option<u64>,
    /// Only on a summary: the ids of the messages that it replaces.
    #[serde(
        default,
        rename = "_summary_of_message_ids",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub summary_of_messages: Vec<String>,
    /// Only on a summary: the ids of the groups that it replaces.
    #[serde(
        default,
        rename = "_summary_of_group_ids",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub summary_of_groups: Vec<String>,
    /// Only on a replaced message: the id of the summary.
    #[serde(
        default,
        rename = "_summarized_by_summary_id",
        skip_serializing_if = "Option::is_none"
    )]
    pub summarized_by: Option<String>,
    /// Keys that this version does not know. They are written again.
    #[serde(flatten)]
    pub unknown: JsonMap,
}

impl GroupMark {
    /// A mark without a count and without a summary.
    pub fn new(id: impl Into<String>, kind: GroupKind, index: usize, has_reasoning: bool) -> Self {
        Self {
            id: id.into(),
            kind,
            index,
            has_reasoning,
            token_count: None,
            token_count_basis: None,
            summary_of_messages: Vec::new(),
            summary_of_groups: Vec::new(),
            summarized_by: None,
            unknown: JsonMap::new(),
        }
    }
}

fn read_group(properties: &JsonMap) -> Option<GroupMark> {
    GroupMark::deserialize(properties.get(GROUP)?).ok()
}

impl Marks {
    /// Reads the marks in the properties of a stored message. A mark with a wrong form counts as missing.
    #[must_use]
    pub fn read(properties: &JsonMap) -> Self {
        let mut group = read_group(properties);
        if let Some(group) = &mut group
            && group.token_count_basis != Some(TOKEN_BASIS)
        {
            group.token_count = None;
        }
        let text = |key| properties.get(key).and_then(Value::as_str);
        let is_set = |key| properties.get(key) == Some(&Value::Bool(true));
        Self {
            group,
            excluded: is_set(EXCLUDED),
            exclude_reason: text(REASON).map(|reason| Cow::Owned(reason.to_owned())),
            pinned: is_set(PINNED),
            turn: text(TURN).map(str::to_owned),
            cache_point: is_set(CACHE_POINT),
        }
    }

    /// Writes the marks into the properties of a message, for a store. A mark that is not there any more goes away.
    ///
    /// A value that [`read`](Self::read) does not understand stays: another version can need it.
    pub fn write(&self, properties: &mut JsonMap) {
        if let Some(group) = &self.group {
            let mut group = group.clone();
            group.token_count_basis = group.token_count.map(|_| TOKEN_BASIS);
            if let Ok(value) = serde_json::to_value(group) {
                properties.insert(GROUP.to_owned(), value);
            }
        } else if read_group(properties).is_some() {
            properties.remove(GROUP);
        }
        if self.excluded || self.group.is_some() || properties.contains_key(EXCLUDED) {
            properties.insert(EXCLUDED.to_owned(), Value::Bool(self.excluded));
        }
        for (key, text) in [
            (REASON, self.exclude_reason.as_deref()),
            (TURN, self.turn.as_deref()),
        ] {
            if let Some(text) = text {
                properties.insert(key.to_owned(), Value::from(text));
            } else if properties.get(key).is_some_and(Value::is_string) {
                properties.remove(key);
            }
        }
        for (key, is_set) in [(PINNED, self.pinned), (CACHE_POINT, self.cache_point)] {
            if is_set {
                properties.insert(key.to_owned(), Value::Bool(true));
            } else if properties.get(key) == Some(&Value::Bool(true)) {
                properties.remove(key);
            }
        }
    }

    /// Hides the message from the model.
    pub fn exclude(&mut self, reason: impl Into<Cow<'static, str>>) {
        self.excluded = true;
        self.exclude_reason = Some(reason.into());
    }
}

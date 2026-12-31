//! Keeps the texts of loaded skills below a limit.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::transcript::{
    Change, CharacterEstimate, Entry, MessageList, Origin, Tokenizer,
};
use agent_framework_core::types::{ContentKind, Message, Result, Role};
use agent_framework_core::{BoxFuture, CompactionContext, CompactionStrategy};

use crate::loaded::skill_of;
use crate::provider::{LOAD_SKILL, READ_SKILL_RESOURCE};

/// The reason on a hidden message. Stored histories have it.
const REASON: &str = "skill_unload";

/// Hides the oldest texts of skills when all of them together have more tokens than the limit.
///
/// Below the limit nothing changes, so a cached prompt stays valid. It hides the call and its result together, and only messages that
/// have nothing else. A text that the model has not answered yet always stays, also above the limit. The model can load a hidden skill
/// again.
///
/// ```
/// use agent_framework_core::Compaction;
/// use agent_framework_skills::LoadedSkillsLimit;
///
/// let compaction = Compaction::new(LoadedSkillsLimit::new(8_000));
/// ```
#[derive(Clone)]
pub struct LoadedSkillsLimit {
    tokens: u64,
    tokenizer: Option<Arc<dyn Tokenizer>>,
}

impl LoadedSkillsLimit {
    /// The most tokens of all texts of skills. Without a tokenizer, four letters are one token.
    #[must_use]
    pub fn new(tokens: u64) -> Self {
        Self {
            tokens,
            tokenizer: None,
        }
    }

    /// Counts with this tokenizer.
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: Arc<dyn Tokenizer>) -> Self {
        self.tokenizer = Some(tokenizer);
        self
    }

    fn hide(&self, list: &mut MessageList, context: &CompactionContext) -> bool {
        let counter = context.counter(self.tokenizer.as_deref());
        let counter = counter.unwrap_or(&CharacterEstimate);
        let loads = loads(&Visible::of(list.entries()), counter);
        let mut tokens: u64 = loads.iter().map(|load| load.tokens).sum();
        let answered = last_answer(list.entries());
        let mut changes = Vec::new();
        for load in loads {
            if tokens <= self.tokens {
                break;
            }
            if load.places.iter().any(|place| Some(*place) > answered) {
                continue;
            }
            tokens -= load.tokens;
            for place in load.places {
                if let Some(entry) = list.entries_mut().get_mut(place) {
                    entry.marks.exclude(REASON);
                    changes.push((entry.key(), entry.marks.clone()));
                }
            }
        }
        let has_changed = !changes.is_empty();
        for (key, marks) in changes {
            if let Some(key) = key {
                list.record(Change::Marks { key, marks });
            }
        }
        has_changed
    }
}

impl CompactionStrategy for LoadedSkillsLimit {
    fn name(&self) -> &'static str {
        "loaded_skills_limit"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let changed = self.hide(messages, &CompactionContext::default());
        Box::pin(std::future::ready(Ok(changed)))
    }

    fn compact_with<'a>(
        &'a self,
        messages: &'a mut MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(std::future::ready(Ok(self.hide(messages, context))))
    }

    fn tokenizer(&self) -> Option<Arc<dyn Tokenizer>> {
        self.tokenizer.clone()
    }
}

/// Calls that only loaded text of skills, with their results.
struct Load {
    places: Vec<usize>,
    call_ids: HashSet<String>,
    /// How many of the entries are in each group.
    groups: HashMap<String, usize>,
    tokens: u64,
}

/// The entries that the model sees, each with its place in the whole list.
struct Visible<'a> {
    entries: Vec<(usize, &'a Entry)>,
    /// How many times somebody looked at an entry. A test proves with it that a long list takes linear time.
    #[cfg(test)]
    looks: std::cell::Cell<usize>,
}

impl<'a> Visible<'a> {
    fn of(entries: &'a [Entry]) -> Self {
        let entries = entries.iter().enumerate();
        Self {
            entries: entries.filter(|(_, entry)| !entry.is_excluded()).collect(),
            #[cfg(test)]
            looks: std::cell::Cell::default(),
        }
    }

    /// The only way to an entry.
    fn get(&self, index: usize) -> Option<(usize, &'a Entry)> {
        #[cfg(test)]
        self.looks.update(|looks| looks + 1);
        self.entries.get(index).copied()
    }

    fn from(&self, index: usize) -> impl Iterator<Item = (usize, &'a Entry)> {
        (index..).map_while(|index| self.get(index))
    }
}

fn loads(visible: &Visible, counter: &dyn Tokenizer) -> Vec<Load> {
    let links = Links::of(visible);
    let starts = 0..visible.entries.len();
    let loads = starts.filter_map(|start| load_at(visible, start, counter));
    loads.filter(|load| links.is_whole_group(load)).collect()
}

/// The load that starts with this entry. None when something else would go with it.
fn load_at(visible: &Visible, start: usize, counter: &dyn Tokenizer) -> Option<Load> {
    let (place, first) = visible.get(start)?;
    let mut open = load_calls(&first.message)?;
    let call_ids = open.iter().map(|id| (*id).to_owned()).collect();
    // Some services refuse reasoning without the call that came after it.
    let before = (0..start).rev().map_while(|index| visible.get(index));
    let reasoning = before.take_while(|(_, entry)| is_reasoning(&entry.message));
    let mut entries: Vec<_> = reasoning.collect();
    entries.push((place, first));
    let mut tokens = 0_u64;
    let mut after = visible.from(start + 1);
    while !open.is_empty() {
        let (place, entry) = after.next()?;
        for content in &entry.message.contents {
            let result = content.as_function_result()?;
            if !open.remove(result.call_id.as_str()) {
                return None;
            }
            skill_of(content)?;
            tokens = tokens.saturating_add(counter.count(result.text()));
        }
        entries.push((place, entry));
    }
    let mut groups = HashMap::new();
    for id in entries.iter().filter_map(|(_, entry)| group_of(entry)) {
        *groups.entry(id.to_owned()).or_default() += 1;
    }
    Some(Load {
        places: entries.into_iter().map(|(place, _)| place).collect(),
        call_ids,
        groups,
        tokens,
    })
}

/// The ids of the calls, when the message has only calls that load text of a skill. None for two calls with one id: nothing here says
/// which result belongs to which call.
fn load_calls(message: &Message) -> Option<HashSet<&str>> {
    let mut ids = HashSet::new();
    for content in &message.contents {
        match &content.kind {
            ContentKind::FunctionCall(call)
                if [LOAD_SKILL, READ_SKILL_RESOURCE].contains(&call.name.as_str()) =>
            {
                if !ids.insert(call.call_id.as_str()) {
                    return None;
                }
            }
            ContentKind::Reasoning(_) => {}
            _ => return None,
        }
    }
    (!ids.is_empty()).then_some(ids)
}

fn is_reasoning(message: &Message) -> bool {
    let is_reasoning = |kind: &ContentKind| matches!(kind, ContentKind::Reasoning(_));
    message.role == Role::ASSISTANT
        && !message.contents.is_empty()
        && message.contents.iter().all(|part| is_reasoning(&part.kind))
}

fn group_of(entry: &Entry) -> Option<&str> {
    entry.marks.group.as_ref().map(|group| &*group.id)
}

/// What ties a load to other messages. It is made once for the whole list.
struct Links<'a> {
    /// How many entries each group has.
    groups: HashMap<&'a str, usize>,
    /// The calls about which a message asks a person, or answers. A load has no such message.
    asked: HashSet<&'a str>,
}

impl<'a> Links<'a> {
    fn of(visible: &Visible<'a>) -> Self {
        let mut links = Self {
            groups: HashMap::new(),
            asked: HashSet::new(),
        };
        for (_, entry) in visible.from(0) {
            if let Some(id) = group_of(entry) {
                *links.groups.entry(id).or_default() += 1;
            }
            links.asked.extend(asked_calls(&entry.message));
        }
        links
    }

    /// Another strategy can have made a larger group, and a question to a person can name the call. A part never goes alone.
    fn is_whole_group(&self, load: &Load) -> bool {
        let mut groups = load.groups.iter();
        groups.all(|(id, count)| self.groups.get(id.as_str()) == Some(count))
            && !load.call_ids.iter().any(|id| self.asked.contains(&**id))
    }
}

/// The ids of the calls about which this message asks a person, or answers.
fn asked_calls(message: &Message) -> impl Iterator<Item = &str> {
    message.contents.iter().filter_map(|content| {
        let call = match &content.kind {
            ContentKind::ApprovalRequest(request) => Some(&request.function_call),
            ContentKind::ApprovalResponse(response) => response.function_call.as_ref(),
            _ => return None,
        };
        call?.as_function_call().map(|call| call.call_id.as_str())
    })
}

/// The last message of the model. What comes after it, the model has not answered yet. A text that a provider put in is no answer.
fn last_answer(entries: &[Entry]) -> Option<usize> {
    entries.iter().rposition(|entry| {
        !entry.is_excluded()
            && entry.message.role == Role::ASSISTANT
            && !matches!(entry.origin, Origin::Context(_))
    })
}

#[cfg(test)]
mod tests {
    use agent_framework_core::types::Content;

    use super::*;
    use crate::provider::SKILL_CONTEXT_NAME;

    /// How many times the check of so many loaded skills looks at an entry.
    fn looks(count: usize) -> usize {
        let load = |number: usize| {
            let id = number.to_string();
            let mut result = Content::function_result(id.as_str(), "text");
            result
                .additional_properties
                .insert(SKILL_CONTEXT_NAME.to_owned(), id.as_str().into());
            [
                Message::new(
                    Role::ASSISTANT,
                    vec![Content::function_call(id, LOAD_SKILL, "{}")],
                ),
                Message::tool(vec![result]),
            ]
        };
        let list: MessageList = (0..count).flat_map(load).collect();
        let visible = Visible::of(list.entries());
        assert_eq!(loads(&visible, &CharacterEstimate).len(), count);
        visible.looks.get()
    }

    #[test]
    fn the_work_grows_with_the_number_of_loaded_skills_and_not_with_its_square() {
        let (one, two, three) = (looks(300), looks(600), looks(900));
        // Each new skill costs the same as the one before it.
        assert_eq!(three - two, two - one);
        assert!(two - one <= 300 * 10, "{one} {two}");
    }
}

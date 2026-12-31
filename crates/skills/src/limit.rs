//! Keeps the texts of loaded skills below a limit.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::transcript::{
    Change, CharacterEstimate, Entry, MessageList, Origin, Tokenizer,
};
use agent_framework_core::types::{ContentKind, Message, Result, Role};
use agent_framework_core::{BoxFuture, CompactionStrategy};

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

    fn hide(&self, list: &mut MessageList) -> bool {
        let counter = self.tokenizer.as_deref().unwrap_or(&CharacterEstimate);
        let loads = loads(list.entries(), counter);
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
        Box::pin(std::future::ready(Ok(self.hide(messages))))
    }

    fn tokenizer(&self) -> Option<Arc<dyn Tokenizer>> {
        self.tokenizer.clone()
    }
}

/// Calls that only loaded text of skills, with their results.
struct Load {
    places: Vec<usize>,
    call_ids: HashSet<String>,
    tokens: u64,
}

fn loads(entries: &[Entry], counter: &dyn Tokenizer) -> Vec<Load> {
    let visible = entries.iter().enumerate();
    let visible: Vec<_> = visible.filter(|(_, entry)| !entry.is_excluded()).collect();
    let starts = 0..visible.len();
    let loads = starts.filter_map(|start| {
        let (before, rest) = visible.split_at_checked(start)?;
        load_at(before, rest, counter)
    });
    let loads = loads.filter(|load| is_whole_group(load, &visible));
    loads.collect()
}

/// The load that starts with the first entry of `rest`. None when something else would go with it.
fn load_at(
    before: &[(usize, &Entry)],
    rest: &[(usize, &Entry)],
    counter: &dyn Tokenizer,
) -> Option<Load> {
    let ((place, first), after) = rest.split_first()?;
    let mut open = load_calls(&first.message)?;
    let call_ids = open.iter().map(|id| (*id).to_owned()).collect();
    // Some services refuse reasoning without the call that came after it.
    let reasoning = before.iter().rev();
    let reasoning = reasoning.take_while(|(_, entry)| is_reasoning(&entry.message));
    let mut places: Vec<_> = reasoning.map(|(place, _)| *place).collect();
    places.push(*place);
    let mut tokens = 0_u64;
    for (place, entry) in after {
        if open.is_empty() {
            break;
        }
        for content in &entry.message.contents {
            let result = content.as_function_result()?;
            if !open.remove(result.call_id.as_str()) {
                return None;
            }
            skill_of(content)?;
            tokens = tokens.saturating_add(counter.count(result.text()));
        }
        places.push(*place);
    }
    let load = Load {
        places,
        call_ids,
        tokens,
    };
    open.is_empty().then_some(load)
}

/// The ids of the calls, when the message has only calls that load text of a skill.
fn load_calls(message: &Message) -> Option<HashSet<&str>> {
    let mut ids = HashSet::new();
    for content in &message.contents {
        match &content.kind {
            ContentKind::FunctionCall(call)
                if [LOAD_SKILL, READ_SKILL_RESOURCE].contains(&call.name.as_str()) =>
            {
                ids.insert(call.call_id.as_str());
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

/// Another strategy can have made a larger group, and a question to a person can name the call. A part never goes alone.
fn is_whole_group(load: &Load, visible: &[(usize, &Entry)]) -> bool {
    let group_of = |entry: &Entry| entry.marks.group.as_ref().map(|group| group.id.clone());
    let is_own = |place: &usize| load.places.contains(place);
    let own = visible.iter().filter(|(place, _)| is_own(place));
    let groups: HashSet<_> = own.filter_map(|(_, entry)| group_of(entry)).collect();
    let mut others = visible.iter().filter(|(place, _)| !is_own(place));
    !others.any(|(_, entry)| {
        group_of(entry).is_some_and(|group| groups.contains(&group))
            || asked_calls(&entry.message).any(|id| load.call_ids.contains(id))
    })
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

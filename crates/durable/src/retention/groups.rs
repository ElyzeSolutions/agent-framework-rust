//! Which messages stay or go together.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use agent_framework_compaction::{approval_pairs, group_messages, open_approvals};
use agent_framework_core::types::{Content, ContentKind, Message};

/// Joins messages to groups. The group of a message is the place of its first message.
pub(crate) struct Groups(Vec<usize>);

impl Groups {
    /// Each message is alone.
    pub(crate) fn new(count: usize) -> Self {
        Self((0..count).collect())
    }

    pub(crate) fn join(&mut self, one: usize, other: usize) {
        let (one, other) = (self.root(one), self.root(other));
        if let Some(parent) = self.0.get_mut(one.max(other)) {
            *parent = one.min(other);
        }
    }

    /// Joins the places with the same key.
    pub(crate) fn join_equal<K: Hash + Eq>(&mut self, keys: impl IntoIterator<Item = (usize, K)>) {
        let mut first = HashMap::new();
        for (place, key) in keys {
            let earlier = *first.entry(key).or_insert(place);
            self.join(earlier, place);
        }
    }

    pub(crate) fn root(&mut self, mut place: usize) -> usize {
        while let Some(parent) = self.0.get(place).copied().filter(|parent| *parent != place) {
            let above = self.0.get(parent).copied().unwrap_or(parent);
            if let Some(parent) = self.0.get_mut(place) {
                *parent = above;
            }
            place = above;
        }
        place
    }
}

/// The group of each message by its place beside others: reasoning, its call and the results after it.
///
/// A call id is not used here, because a program can use one again for another call.
pub(crate) fn side_by_side(messages: &[&Message]) -> Vec<usize> {
    let copies: Vec<_> = (messages.iter().enumerate())
        .map(|(place, message)| without_ids(message, place))
        .collect();
    let mut groups = Vec::with_capacity(copies.len());
    let mut numbers = HashMap::new();
    for span in group_messages(&copies) {
        let next = numbers.len();
        let number = *numbers.entry(span.group_id).or_insert(next);
        groups.extend((span.first..=span.last).map(|_| number));
    }
    groups
}

/// A copy in which no id is like another one.
fn without_ids(message: &Message, place: usize) -> Message {
    let mut message = message.clone();
    message.message_id = None;
    for (number, content) in message.contents.iter_mut().enumerate() {
        if let Some(id) = call_id_mut(content) {
            *id = format!("{place}_{number}");
        }
    }
    message
}

fn call_id_mut(content: &mut Content) -> Option<&mut String> {
    match &mut content.kind {
        ContentKind::FunctionCall(call) => Some(&mut call.call_id),
        ContentKind::FunctionResult(result) => Some(&mut result.call_id),
        ContentKind::McpCall(call) => Some(&mut call.call_id),
        ContentKind::McpResult(result) => Some(&mut result.call_id),
        _ => None,
    }
}

/// A call or a result: whether a server of the model service runs it, the id of the provider, and the framework id.
enum Part<'a> {
    Call(bool, &'a str, Option<&'a str>),
    Result(bool, &'a str, Option<&'a str>),
}

fn part(content: &Content) -> Option<Part<'_>> {
    match &content.kind {
        ContentKind::FunctionCall(call) => {
            Some(Part::Call(false, &call.call_id, call.id.as_deref()))
        }
        ContentKind::McpCall(call) => Some(Part::Call(true, &call.call_id, None)),
        ContentKind::FunctionResult(result) => {
            Some(Part::Result(false, &result.call_id, result.id.as_deref()))
        }
        ContentKind::McpResult(result) => Some(Part::Result(true, &result.call_id, None)),
        _ => None,
    }
}

/// The message of a call without a result, and the framework id of the call.
type Waiting<'a> = (usize, Option<&'a str>);

/// What calls say about the messages of a conversation.
#[derive(Default)]
pub(crate) struct Calls {
    /// A call and its result, or two calls that nobody can tell apart.
    pub(crate) links: Vec<(usize, usize)>,
    /// Messages with a call or a question that has no answer.
    pub(crate) open: HashSet<usize>,
}

/// Finds the results of the calls.
///
/// When a second call with the same id starts before the first one has its result, the framework ids say which one a result answers.
/// Without them nobody can say it, and then all of them stay open. After a result the id is free for another call.
pub(crate) fn calls(messages: &[&Message]) -> Calls {
    let mut waiting: HashMap<(bool, &str), Vec<Waiting<'_>>> = HashMap::new();
    let mut finished: HashMap<(bool, &str), usize> = HashMap::new();
    let mut found = Calls::default();
    for (place, message) in messages.iter().enumerate() {
        for content in &message.contents {
            match part(content) {
                Some(Part::Call(_, "", _)) => {
                    found.open.insert(place);
                }
                Some(Part::Call(hosted, id, own)) => {
                    finished.remove(&(hosted, id));
                    let calls = waiting.entry((hosted, id)).or_default();
                    found
                        .links
                        .extend(calls.first().map(|(first, _)| (*first, place)));
                    calls.push((place, own));
                }
                Some(Part::Result(_, "", _)) | None => {}
                Some(Part::Result(hosted, id, own)) => {
                    let key = (hosted, id);
                    let calls = waiting.entry(key).or_default();
                    let exact = calls
                        .iter()
                        .position(|(_, call)| call.is_some() && *call == own);
                    let answered = exact.or((calls.len() == 1).then_some(0));
                    if let Some(answered) = answered {
                        let (call, _) = calls.remove(answered);
                        found.links.push((call, place));
                        finished.insert(key, call);
                    } else {
                        let call = calls.first().map(|(call, _)| call);
                        let call = call.or_else(|| finished.get(&key));
                        found.links.extend(call.map(|call| (*call, place)));
                    }
                }
            }
        }
    }
    let waiting = waiting.into_values().flatten();
    found.open.extend(waiting.map(|(place, _)| place));
    questions(messages, &mut found);
    found
}

/// A question to a person and its answer go together too.
fn questions(messages: &[&Message], found: &mut Calls) {
    let is_question = |content: &Content| matches!(content.kind, ContentKind::ApprovalRequest(_));
    let asks = |message: &Message| message.contents.iter().any(is_question);
    if !messages.iter().any(|message| asks(message)) {
        return;
    }
    let copies: Vec<Message> = messages.iter().map(|message| (*message).clone()).collect();
    let pairs = approval_pairs(&copies);
    let answered: HashSet<usize> = pairs.iter().map(|(question, _)| *question).collect();
    let open = (copies.iter().enumerate())
        .filter(|(place, message)| asks(message) && !answered.contains(place));
    found.open.extend(open.map(|(place, _)| place));
    // One message can have two questions, and an answer to only one of them.
    found.open.extend(open_approvals(&copies));
    found.links.extend(pairs);
}

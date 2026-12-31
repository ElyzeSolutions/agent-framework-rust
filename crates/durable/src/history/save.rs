//! From the messages of the agent back to the state.

use std::collections::{HashMap, HashSet};
use std::fmt;

use agent_framework_core::types::{AgentResponse, JsonMap, Message, Result, Role};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::load::views;
use super::messages::{Batch, Stored};
use super::places::{Names, Place, Placed, by_name, placed, set_name};
use super::summary::{covered, relink, rename_group};
use super::{INPUT, LOADED, clean};
use crate::invalid;
use crate::state::{Outcome, SessionState, add_answer, core_message, outcome_of};

const HISTORY: &str = "conversationHistory";
const PROPERTIES: &str = "extensionData";

/// The turn that ended.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct TurnEnd<'a> {
    /// The id of the turn.
    pub correlation_id: &'a str,
    /// The answer. `None`: the run failed.
    pub answer: Option<&'a AgentResponse>,
    /// The time of the new entries.
    pub now: DateTime<Utc>,
}

impl<'a> TurnEnd<'a> {
    /// The end of the turn with this id.
    #[must_use]
    pub fn new(
        correlation_id: &'a str,
        answer: Option<&'a AgentResponse>,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            correlation_id,
            answer,
            now,
        }
    }
}

impl fmt::Debug for TurnEnd<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnEnd")
            .field("correlation_id", &self.correlation_id)
            .field("has_answer", &self.answer.is_some())
            .finish_non_exhaustive()
    }
}

/// What went into the conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    inputs: HashSet<u64>,
}

impl Kept {
    /// True when the conversation has the input message with this number, see [`mark_inputs`](super::mark_inputs).
    #[must_use]
    pub fn has_input(&self, number: usize) -> bool {
        u64::try_from(number).is_ok_and(|number| self.inputs.contains(&number))
    }
}

/// What a message of the agent is for the conversation.
enum Part {
    /// The message with this number was there before.
    Old(usize),
    /// A summary, or another message that compaction put between old ones.
    Between,
    /// It belongs to the turn.
    New,
}

/// Brings the messages of the agent into the conversation. The state must be the one that [`load`](super::load) read.
///
/// - New messages of the turn become one request and one answer. A run that failed can have some of them, too.
/// - A summary gets an entry at its place.
/// - An old message takes over the marks of compaction. An old message that is not there any more is hidden from the model, and it
///   stays in the state. Another change of an old message is not saved.
///
/// Nothing changes when there is an error.
///
/// # Errors
///
/// A message has a value that the saved form does not allow.
pub fn save(state: &mut SessionState, messages: &[Message], turn: TurnEnd<'_>) -> Result<Kept> {
    let mut names = Names::of(state.entries());
    let old = placed(state.entries(), &mut names)?;
    let mut save = Save {
        views: views(&old)?,
        history: state.history().to_vec(),
        parts: Vec::new(),
        old: &old,
        messages,
        turn,
    };
    save.sort()?;
    names.reserve(
        messages
            .iter()
            .filter_map(|message| message.message_id.as_deref()),
    );
    let (history, kept) = save.apply(names)?;
    state.change(|data| {
        data.insert(HISTORY.to_owned(), history.into());
        Ok(())
    })?;
    Ok(kept)
}

struct Save<'a> {
    old: &'a [Placed<'a>],
    views: Vec<Option<Message>>,
    /// The entries. New ones come at the end.
    history: Vec<Value>,
    messages: &'a [Message],
    /// What each message is. `None`: it is of an entry that is not there any more.
    parts: Vec<Option<Part>>,
    turn: TurnEnd<'a>,
}

impl Save<'_> {
    fn sort(&mut self) -> Result<()> {
        let known = by_name(self.old);
        let loaded = |message: &Message| -> Option<Option<usize>> {
            let id = message.additional_properties.get(LOADED)?.as_str()?;
            Some(known.get(id).copied())
        };
        let last = self
            .messages
            .iter()
            .rposition(|message| loaded(message).is_some());
        for (number, message) in self.messages.iter().enumerate() {
            let links = covered(message)?;
            let part = match loaded(message) {
                Some(None) => None,
                Some(Some(old)) if links.is_some() && self.is_rewritten(old, message)? => {
                    Some(Part::Between)
                }
                Some(Some(old)) => Some(Part::Old(old)),
                None if links.is_some() || last.is_some_and(|last| number < last) => {
                    Some(Part::Between)
                }
                None => Some(Part::New),
            };
            self.parts.push(part);
        }
        Ok(())
    }

    /// True when a summary that was there before says something else now.
    fn is_rewritten(&self, old: usize, message: &Message) -> Result<bool> {
        let Some(view) = self.views.get(old).and_then(Option::as_ref) else {
            return Ok(true);
        };
        let text = |message: &Message| {
            core_message(message).map(|mut json| {
                json.remove("additional_properties");
                json
            })
        };
        Ok(text(view)? != text(message)? || covered(view)? != covered(message)?)
    }

    fn apply(mut self, mut names: Names) -> Result<(Vec<Value>, Kept)> {
        let end = self.history.len();
        let (mut places, kept) = self.add_turn(&mut names)?;
        let summaries = self.store_summaries(&mut names, usize::from(end < self.history.len()))?;
        let renamed = self.renamed(&summaries)?;
        self.mark_old(&renamed)?;
        self.mark_new(end, &renamed);

        // A summary at the front stays behind what the model does not get, for example a failed turn.
        let first = self.views.iter().position(Option::is_some);
        let first = first.and_then(|first| self.old.get(first));
        let mut before = first.map_or((end, 0), |first| first.place);
        let mut summaries: HashMap<usize, Stored> = summaries.into_iter().collect();
        let mut inserts = Vec::new();
        for (number, part) in self.parts.iter().enumerate() {
            let place = match part {
                Some(Part::Old(old)) => self.old.get(*old).map(|old| old.place),
                Some(Part::New) => places.remove(&number),
                Some(Part::Between) => {
                    if let Some(mut summary) = summaries.remove(&number) {
                        relink_json(&mut summary, &renamed);
                        inserts.push((before, summary.json));
                    }
                    None
                }
                None => None,
            };
            if let Some((entry, index)) = place {
                before = (entry, index + 1);
            }
        }
        let history = insert(self.history, inserts, self.turn.now)?;
        Ok((history, kept))
    }

    /// Adds the request and the answer of the turn. Tells the place of each message.
    fn add_turn(&mut self, names: &mut Names) -> Result<(HashMap<usize, Place>, Kept)> {
        let new = (self.parts.iter().zip(self.messages).enumerate())
            .filter(|(_, (part, _))| matches!(part, Some(Part::New)))
            .map(|(number, (_, message))| (number, message));
        let new: Vec<(usize, &Message)> = new.collect();
        let input = |message: &Message| message.additional_properties.get(INPUT)?.as_u64();
        let inputs = new.iter().filter_map(|(_, message)| input(message));
        let kept = Kept {
            inputs: inputs.collect(),
        };
        let last = new
            .iter()
            .rposition(|(_, message)| input(message).is_some());
        let split = last.map_or_else(
            || {
                let is_answer = |(_, message): &(usize, &Message)| message.role == Role::ASSISTANT;
                new.iter().position(is_answer).unwrap_or(new.len())
            },
            |last| last + 1,
        );
        let (request, answer) = new.split_at_checked(split).unwrap_or((&new, &[]));
        let mut places = HashMap::new();
        for (kind, messages) in [("request", request), ("response", answer)] {
            if messages.is_empty() {
                continue;
            }
            let entry = self.history.len();
            let batch = Batch {
                kind,
                turn: self.turn.correlation_id,
                number: usize::from(kind == "response" && !request.is_empty()),
            };
            let mut stored = Vec::new();
            for (index, (number, message)) in messages.iter().enumerate() {
                stored.push(Value::Object(batch.store(index, message, names)?.json));
                places.insert(*number, (entry, index));
            }
            self.history.push(self.entry(kind, stored)?);
        }
        Ok((places, kept))
    }

    fn entry(&self, kind: &str, messages: Vec<Value>) -> Result<Value> {
        let TurnEnd {
            correlation_id,
            answer,
            now,
        } = self.turn;
        let at = crate::time::write(now);
        let mut entry = new_entry(kind, &at, messages);
        entry.insert("correlationId".to_owned(), correlation_id.into());
        if let Some(answer) = answer.filter(|_| kind == "response") {
            add_answer(&mut entry, answer)?;
            if outcome_of(answer) == Some(Outcome::Failed) {
                entry.insert("$type".to_owned(), "errorResponse".into());
            }
        }
        Ok(entry.into())
    }

    fn store_summaries(&self, names: &mut Names, first: usize) -> Result<Vec<(usize, Stored)>> {
        let between = (self.parts.iter().zip(self.messages).enumerate())
            .filter(|(_, (part, _))| matches!(part, Some(Part::Between)));
        let mut stored = Vec::new();
        for (count, (number, (_, message))) in between.enumerate() {
            let batch = Batch {
                kind: "compaction",
                turn: self.turn.correlation_id,
                number: first + count,
            };
            let mut summary = batch.store(0, message, names)?;
            if message.message_id.as_deref() != Some(summary.id.as_str())
                && let Some(properties) = properties_mut(&mut summary.json)
            {
                rename_group(properties, &summary.id);
            }
            stored.push((number, summary));
        }
        Ok(stored)
    }

    /// For each replaced message: the old and the new id of its summary.
    fn renamed(&self, summaries: &[(usize, Stored)]) -> Result<Renamed> {
        let mut renamed = Renamed::new();
        for (number, summary) in summaries {
            let Some(message) = self.messages.get(*number) else {
                continue;
            };
            let old = message.message_id.as_deref().filter(|id| !id.is_empty());
            let Some(old) = old.filter(|old| *old != summary.id) else {
                continue;
            };
            for source in covered(message)?.unwrap_or_default() {
                let links = renamed.entry(source.to_owned()).or_default();
                links.insert(old.to_owned(), summary.id.clone());
            }
        }
        Ok(renamed)
    }

    /// Writes the marks of compaction on the old messages.
    fn mark_old(&mut self, renamed: &Renamed) -> Result<()> {
        let mut marks: HashMap<usize, JsonMap> = HashMap::new();
        for (part, message) in self.parts.iter().zip(self.messages) {
            if let Some(Part::Old(old)) = part {
                let mut message = message.clone();
                clean(&mut message);
                marks.insert(*old, message.additional_properties);
            }
        }
        for (number, (old, view)) in self.old.iter().zip(&self.views).enumerate() {
            let saved = old
                .message
                .json()
                .get(PROPERTIES)
                .and_then(Value::as_object);
            let mut properties = marks.remove(&number).unwrap_or_else(|| {
                let mut properties = saved.cloned().unwrap_or_default();
                if view.is_some() {
                    properties.insert("_excluded".to_owned(), true.into());
                }
                properties
            });
            if let Some(renamed) = renamed.get(&old.id) {
                relink(&mut properties, renamed);
            }
            let is_same = saved.map_or(properties.is_empty(), |saved| *saved == properties);
            if is_same && !old.is_new_id {
                continue;
            }
            let (entry, index) = old.place;
            let messages = self.history.get_mut(entry).and_then(messages_mut);
            let message = messages.and_then(|messages| messages.get_mut(index));
            let Some(message) = message.and_then(Value::as_object_mut) else {
                continue;
            };
            if old.is_new_id {
                set_name(message, &old.id)?;
            }
            if properties.is_empty() {
                message.remove(PROPERTIES);
            } else {
                message.insert(PROPERTIES.to_owned(), properties.into());
            }
        }
        Ok(())
    }

    /// Repairs the links in the new entries, which start at `first`.
    fn mark_new(&mut self, first: usize, renamed: &Renamed) {
        for message in (self.history.iter_mut().skip(first))
            .filter_map(messages_mut)
            .flatten()
            .filter_map(Value::as_object_mut)
        {
            let own = message
                .get("pythonHistoryId")
                .or_else(|| message.get("messageId"));
            let id = own.and_then(Value::as_str);
            if let Some(renamed) = id.and_then(|id| renamed.get(id))
                && let Some(properties) = properties_mut(message)
            {
                relink(properties, renamed);
            }
        }
    }
}

/// For the id of a message: the old and the new ids of its summaries.
type Renamed = HashMap<String, HashMap<String, String>>;

fn relink_json(summary: &mut Stored, renamed: &Renamed) {
    if let Some(renamed) = renamed.get(&summary.id)
        && let Some(properties) = properties_mut(&mut summary.json)
    {
        relink(properties, renamed);
    }
}

fn properties_mut(message: &mut JsonMap) -> Option<&mut JsonMap> {
    message.get_mut(PROPERTIES)?.as_object_mut()
}

fn messages_mut(entry: &mut Value) -> Option<&mut Vec<Value>> {
    entry.get_mut("messages")?.as_array_mut()
}

fn new_entry(kind: &str, at: &str, messages: Vec<Value>) -> JsonMap {
    JsonMap::from_iter([
        ("$type".to_owned(), kind.into()),
        ("createdAt".to_owned(), at.into()),
        ("messages".to_owned(), messages.into()),
    ])
}

/// Puts each summary before the message at its place. An entry with a summary in the middle becomes two.
fn insert(
    history: Vec<Value>,
    mut inserts: Vec<(Place, JsonMap)>,
    now: DateTime<Utc>,
) -> Result<Vec<Value>> {
    if inserts.is_empty() {
        return Ok(history);
    }
    // Two summaries at one place stay in their order.
    inserts.sort_by_key(|(place, _)| *place);
    let mut inserts = inserts.into_iter().peekable();
    let at = crate::time::write(now);
    let mut new = Vec::with_capacity(history.len() + inserts.len());
    let last = history.len();
    for (number, mut entry) in history.into_iter().enumerate() {
        let mut done = 0;
        while let Some(((_, index), summary)) = inserts.next_if(|((entry, _), _)| *entry == number)
        {
            let messages = messages_mut(&mut entry)
                .ok_or_else(|| invalid("An entry of the conversation needs messages."))?;
            let count = index.saturating_sub(done).min(messages.len());
            if count > 0 {
                let rest = messages.split_off(count);
                let mut tail = entry.clone();
                if let Some(messages) = messages_mut(&mut tail) {
                    *messages = rest;
                }
                new.push(std::mem::replace(&mut entry, tail));
                done = index;
            }
            new.push(new_entry("compaction", &at, vec![summary.into()]).into());
        }
        // The summary was behind the last message, and an entry without messages says nothing.
        if done == 0 || messages_mut(&mut entry).is_some_and(|messages| !messages.is_empty()) {
            new.push(entry);
        }
    }
    let rest = inserts.filter(|((entry, _), _)| *entry >= last);
    new.extend(rest.map(|(_, summary)| {
        let summary = json!(summary);
        Value::Object(new_entry("compaction", &at, vec![summary]))
    }));
    Ok(new)
}

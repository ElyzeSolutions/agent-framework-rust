//! Which messages an agent has already.
//!
//! The entity of an agent keeps its conversation. In a loop the same messages come back with each answer of another agent, so each
//! message gets the id of its first place, and the entity gets each one only once. The text alone is no name: two equal texts can be
//! two messages.
//!
//! Nothing of this is saved. Each turn makes the same list again out of the history.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use agent_framework_core::types::{AgentResponse, Message, Result};
use agent_framework_workflows::{
    AgentExecutorResponse, AgentView, DataValue, WorkflowData as _, speak_for_itself,
};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::state::{hex, message_identity};

/// Marks a message for one call of a filter.
const MARK: &str = "_durable_place";

/// A message with the id of its place.
#[derive(Clone)]
pub(super) struct Placed {
    pub(super) id: String,
    /// Names the content.
    pub(super) content: String,
    pub(super) message: Message,
}

impl Placed {
    fn new(id: String, message: Message) -> Result<Self> {
        let content = message_identity(&message)?;
        Ok(Self {
            id,
            content,
            message,
        })
    }
}

/// The messages of an answer with their ids.
struct Answer {
    /// The value whose address is the key. While it lives, no other value can have the address.
    _held: DataValue,
    all: Vec<Placed>,
    latest: Vec<Placed>,
}

/// The known answers and messages of a run.
#[derive(Default)]
pub(super) struct Ledger {
    instance: String,
    answers: HashMap<*const AgentExecutorResponse, Rc<Answer>>,
    count: u64,
    /// What each agent got.
    sent: HashMap<String, HashSet<(String, String)>>,
    /// How many inputs each agent had.
    inputs: HashMap<String, u64>,
    /// The ids for a message that a filter gives more than once: agent, message, number.
    copies: HashMap<(String, String, usize), String>,
}

impl Ledger {
    pub(super) fn new(instance: String) -> Self {
        Self {
            instance,
            ..Self::default()
        }
    }

    /// The id of a place in this run.
    fn id(&self, place: &[&str]) -> String {
        let mut hash = Sha256::new();
        for part in std::iter::once(self.instance.as_str()).chain(place.iter().copied()) {
            hash.update((part.len() as u64).to_be_bytes());
            hash.update(part.as_bytes());
        }
        format!("wf:occurrence:{}", hex(&hash.finalize()))
    }

    /// Learns the answers in a message of an executor, before the message goes to several others. `input` is what the executor got.
    /// `scope` is the instance when another workflow made the message.
    pub(super) fn learn(
        &mut self,
        data: &DataValue,
        input: Option<&DataValue>,
        scope: &str,
    ) -> Result<()> {
        for answer in answers_in(data) {
            self.identify(answer, input, scope)?;
        }
        Ok(())
    }

    fn identify(
        &mut self,
        data: &DataValue,
        input: Option<&DataValue>,
        scope: &str,
    ) -> Result<Rc<Answer>> {
        let Some(answer) = data.downcast_ref::<AgentExecutorResponse>() else {
            // Only `answers_in` calls this, and it gives nothing else.
            return Err(crate::invalid("The message is no answer of an agent."));
        };
        let key = std::ptr::from_ref(answer);
        if let Some(known) = self.answers.get(&key) {
            return Ok(Rc::clone(known));
        }
        let mut before = Vec::new();
        for prior in input.map_or_else(Vec::new, answers_in) {
            let known = self.identify(prior, None, "")?;
            // The executor only passed it on.
            if prior.downcast_ref::<AgentExecutorResponse>() == Some(answer) {
                return Ok(self.keep(key, data, known.all.clone(), known.latest.clone()));
            }
            before.extend(known.all.iter().cloned());
        }
        let number = self.count.to_string();
        self.count += 1;
        let place = |kind: &str, index: usize| {
            let index = index.to_string();
            self.id(&[scope, &answer.executor_id, &number, kind, &index])
        };
        let latest = answer.agent_response.messages.iter().enumerate();
        let latest: Vec<Placed> = latest
            .map(|(index, message)| Placed::new(place("output", index), message.clone()))
            .collect::<Result<_>>()?;
        let mut all: Vec<Placed> = (answer.full_conversation.iter())
            .enumerate()
            .map(|(index, message)| Placed::new(place("context", index), message.clone()))
            .collect::<Result<_>>()?;
        // The answer stands at the end of the conversation. The messages before it can come from the input.
        let own = all.len().saturating_sub(latest.len());
        let (history, end) = all.split_at_mut(own);
        let is_at_end = same_contents(end, &latest);
        take_ids(history, &before);
        if is_at_end {
            end.clone_from_slice(&latest);
        } else {
            take_ids(end, &before);
            take_ids(end, &latest);
        }
        Ok(self.keep(key, data, all, latest))
    }

    fn keep(
        &mut self,
        key: *const AgentExecutorResponse,
        data: &DataValue,
        all: Vec<Placed>,
        latest: Vec<Placed>,
    ) -> Rc<Answer> {
        let answer = Rc::new(Answer {
            _held: data.clone(),
            all,
            latest,
        });
        self.answers.insert(key, Rc::clone(&answer));
        answer
    }

    /// The number of the next input of an agent.
    pub(super) fn next_input(&mut self, agent: &str) -> u64 {
        let inputs = self.inputs.entry(agent.to_owned()).or_default();
        let number = *inputs;
        *inputs += 1;
        number
    }

    /// Names messages that are not a part of an answer.
    pub(super) fn place_new(
        &self,
        agent: &str,
        input: u64,
        messages: Vec<Message>,
    ) -> Result<Vec<Placed>> {
        let messages = messages.into_iter().enumerate();
        let placed = messages.map(|(index, message)| {
            let id = self.id(&["input", agent, &input.to_string(), &index.to_string()]);
            Placed::new(id, message)
        });
        placed.collect()
    }

    /// Names what an agent sees of an answer. `ordinal` is the place of the answer in a list.
    pub(super) fn place_seen(
        &mut self,
        agent: &str,
        (input, ordinal): (u64, usize),
        answer: &DataValue,
        view: &AgentView,
    ) -> Result<Vec<Placed>> {
        let known = self.identify(answer, None, "")?;
        let Some(prior) = answer.downcast_ref::<AgentExecutorResponse>() else {
            return Ok(Vec::new());
        };
        if view.is_last_answer_only() {
            return Ok(known.latest.clone());
        }
        let seen = view.select(prior);
        let places = places(view, prior, &seen);
        let mut found: Vec<Placed> = Vec::new();
        let mut unclear = Vec::new();
        // The known message of each found one, and how often its place came before.
        let mut sources: Vec<Option<(String, usize)>> = Vec::new();
        let mut times: HashMap<usize, usize> = HashMap::new();
        for (index, message) in seen.into_iter().enumerate() {
            let place = places.get(index).copied().flatten();
            let source = place.and_then(|place| Some((place, known.all.get(place)?)));
            sources.push(source.map(|(place, source)| {
                let count = times.entry(place).or_default();
                *count += 1;
                (source.id.clone(), *count - 1)
            }));
            let one = Placed::new(String::new(), message)?;
            if source.is_none() {
                unclear.push(one.clone());
            }
            found.push(one);
        }
        let mut repeats: HashMap<String, usize> = HashMap::new();
        let mut unclear = by_content(unclear, &known, &mut repeats).into_iter();
        for (index, (one, source)) in found.iter_mut().zip(sources).enumerate() {
            let place = [input.to_string(), ordinal.to_string(), index.to_string()];
            let [input, ordinal, index] = &place;
            let new = self.id(&["selection", agent, input, ordinal, index]);
            // A filter that gives a known message twice does so with each answer. That is no new message each time.
            one.id = match source.or_else(|| unclear.next().flatten()) {
                None => new,
                Some((id, 0)) => id,
                Some((id, number)) => {
                    let key = (agent.to_owned(), id, number);
                    self.copies.entry(key).or_insert(new).clone()
                }
            };
        }
        Ok(found)
    }

    /// Takes out what the agent has already, and notes the rest as sent.
    pub(super) fn unsent(&mut self, agent: &str, messages: &[Placed]) -> Vec<Placed> {
        let sent = self.sent.entry(agent.to_owned()).or_default();
        let new = messages.iter().filter(|one| {
            // A message with new content counts as new, also at its old place.
            sent.insert((one.id.clone(), one.content.clone()))
        });
        new.cloned().collect()
    }

    /// Makes the message for the next executors out of the answer of an agent and what the agent saw.
    pub(super) fn answer(
        &mut self,
        agent: &str,
        input: u64,
        seen: Vec<Placed>,
        mut response: AgentResponse,
    ) -> Result<DataValue> {
        for message in &mut response.messages {
            speak_for_itself(&mut message.role);
        }
        let latest = response.messages.iter().enumerate();
        let latest: Vec<Placed> = latest
            .map(|(index, message)| {
                let id = self.id(&["agent", agent, &input.to_string(), &index.to_string()]);
                Placed::new(id, message.clone())
            })
            .collect::<Result<_>>()?;
        let all: Vec<Placed> = seen.into_iter().chain(latest.iter().cloned()).collect();
        let answer = DataValue::new(AgentExecutorResponse::new(
            agent,
            response,
            all.iter().map(|one| one.message.clone()).collect(),
        ));
        // The entity has its own answer already.
        self.unsent(agent, &latest);
        if let Some(held) = answer.downcast_ref::<AgentExecutorResponse>() {
            self.keep(std::ptr::from_ref(held), &answer, all, latest);
        }
        Ok(answer)
    }
}

/// Reads answers out of their JSON, so that they have an address. All other values stay as they are.
pub(super) fn with_address(data: DataValue) -> DataValue {
    if let Some(items) = data.items() {
        return DataValue::list(items.iter().cloned().map(with_address).collect());
    }
    let is_answer = *data.data_type() == AgentExecutorResponse::data_type();
    match data.get::<AgentExecutorResponse>() {
        Some(answer) if is_answer && data.downcast_ref::<AgentExecutorResponse>().is_none() => {
            DataValue::new(answer)
        }
        _ => data,
    }
}

/// The answers in a message: one, or a list of them.
pub(super) fn answers_in(data: &DataValue) -> Vec<&DataValue> {
    let is_answer = |data: &&DataValue| data.downcast_ref::<AgentExecutorResponse>().is_some();
    match data.items() {
        Some(items) if !items.is_empty() && items.iter().all(|item| is_answer(&item)) => {
            items.iter().collect()
        }
        Some(_) => Vec::new(),
        None => Some(data).into_iter().filter(is_answer).collect(),
    }
}

/// The place in the conversation for each message that a view gave. `None`: the filter made the message.
///
/// A filter gives copies, and two equal messages can stand at two places. So the filter runs again on messages with a mark. When it
/// looks at the marks and gives something else, no place is known.
fn places(view: &AgentView, prior: &AgentExecutorResponse, seen: &[Message]) -> Vec<Option<usize>> {
    let mut marked = prior.clone();
    for (place, message) in marked.full_conversation.iter_mut().enumerate() {
        let properties = &mut message.additional_properties;
        properties.insert(MARK.to_owned(), Value::from(place));
    }
    let mut marked = view.select(&marked);
    let places: Vec<Option<usize>> = marked
        .iter_mut()
        .map(|message| message.additional_properties.remove(MARK)?.as_u64())
        .map(|place| usize::try_from(place?).ok())
        .collect();
    if marked == seen { places } else { Vec::new() }
}

/// Finds the known messages by their content: the id of each, and how often it came before. `None`: it is new.
fn by_content(
    mut found: Vec<Placed>,
    known: &Answer,
    repeats: &mut HashMap<String, usize>,
) -> Vec<Option<(String, usize)>> {
    let ids: HashSet<&str> = known.all.iter().map(|one| one.id.as_str()).collect();
    let more = known.latest.iter();
    let more = more.filter(|one| !ids.contains(one.id.as_str()));
    take_ids(&mut found, &known.all);
    let sources: Vec<Placed> = known.all.iter().chain(more).cloned().collect();
    take_ids(&mut found, &sources);
    let source = |one: Placed| {
        if !one.id.is_empty() {
            return Some((one.id, 0));
        }
        let source = sources
            .iter()
            .find(|source| source.content == one.content)?;
        let number = repeats.entry(source.id.clone()).or_default();
        *number += 1;
        Some((source.id.clone(), *number))
    };
    found.into_iter().map(source).collect()
}

fn same_contents(left: &[Placed], right: &[Placed]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(a, b)| a.content == b.content)
}

/// Gives messages the ids of the same messages in `sources`. One that is not clear keeps its id: it is better to send a message twice
/// than to lose one.
fn take_ids(messages: &mut [Placed], sources: &[Placed]) {
    let count = messages.len();
    if count == 0 || sources.is_empty() {
        return;
    }
    // The whole list, its end or its start: the order says which one of two equal messages it is.
    let end = sources.len().saturating_sub(count);
    let parts = [sources.get(end..), sources.get(..count)];
    if let Some(part) = parts
        .into_iter()
        .flatten()
        .find(|part| same_contents(messages, part))
    {
        for (message, source) in messages.iter_mut().zip(part) {
            message.id.clone_from(&source.id);
        }
        return;
    }
    let mut by_name: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    let mut by_content: HashMap<&str, Vec<&str>> = HashMap::new();
    for source in sources {
        if let Some(name) = source.message.message_id.as_deref() {
            by_name.entry(name).or_default().insert(&source.id);
        }
        let same = by_content.entry(&source.content).or_default();
        // Two branches can bring the same message.
        if !same.contains(&source.id.as_str()) {
            same.push(&source.id);
        }
    }
    let mut wanted: HashMap<String, usize> = HashMap::new();
    for message in &*messages {
        *wanted.entry(message.content.clone()).or_default() += 1;
    }
    let mut used: HashSet<&str> = HashSet::new();
    let mut next: HashMap<String, usize> = HashMap::new();
    for message in messages {
        let name = message.message.message_id.as_deref();
        let named = name.and_then(|name| by_name.get(name));
        let named = named.filter(|ids| ids.len() == 1);
        let mut found = named.and_then(|ids| ids.first().copied());
        if found.is_none()
            && let Some(same) = by_content.get(message.content.as_str())
        {
            let count = wanted.get(&message.content).copied().unwrap_or_default();
            let place = next.entry(message.content.clone()).or_default();
            if same.len() == 1 || same.len() == count {
                found = same.get(*place).copied();
            }
            *place += 1;
        }
        if let Some(id) = found.filter(|id| used.insert(id)) {
            message.id = id.to_owned();
        }
    }
}

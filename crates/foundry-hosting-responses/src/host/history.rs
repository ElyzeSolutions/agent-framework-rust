//! The conversation of a host that keeps it itself.
//!
//! The store of the answers has all items, also the ones of a turn that failed or that never ended. The session says which ones the
//! conversation accepted.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_core::types::{JsonMap, Message};
use agent_framework_foundry_hosting::StoreResult;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::input::check_default;
use super::session::{COMMITTED, value};
use crate::convert::{filled, history_messages, kind_of, text};
use crate::failure::{Failure, Result};
use crate::server::Exchange;
use crate::store::ResponseStore;

/// Items of turns that the conversation did not accept.
const REJECTED: &str = "_foundry_rejected_responses_history_ids";
/// The last item that the conversation accepted.
const BOUNDARY: &str = "_foundry_responses_history_boundary";
/// What the parser made of the input, by the ids of the items.
const PARSED: &str = "_foundry_parsed_responses_inputs";

/// What the parser made of one item. The first item of an input has the messages of all of them.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Parsed {
    group_id: String,
    response_id: String,
    index: usize,
    count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    messages: Option<Vec<Message>>,
}

type AllParsed = BTreeMap<String, Parsed>;

/// Reads the conversation of one turn.
pub(super) struct History<'a> {
    pub(super) exchange: &'a Exchange,
    pub(super) store: &'a Arc<dyn ResponseStore>,
    pub(super) has_parser: bool,
}

/// The messages before the input, and what the session of this turn has to remember.
#[derive(Debug, Default)]
pub(super) struct Past {
    pub(super) messages: Vec<Message>,
    rejected: Option<BTreeSet<String>>,
    boundary: Option<String>,
    parsed: AllParsed,
}

fn invalid(text: &'static str) -> Failure {
    Failure::public(text)
}

fn of_store<T>(result: StoreResult<T>) -> Result<T> {
    result.map_err(|error| Failure::internal(error.into()))
}

fn parsed(session: Option<&Session>) -> Result<AllParsed> {
    let Some(session) = session else {
        return Ok(AllParsed::new());
    };
    let Some(state) = value(session, PARSED)? else {
        return Ok(AllParsed::new());
    };
    let wrong = || invalid("Stored parsed Responses history state is invalid.");
    let Value::Object(state) = state else {
        return Err(wrong());
    };
    let entry = |(id, marker): (String, Value)| {
        let marker: Parsed = serde_json::from_value(marker)
            .map_err(|_| invalid("Stored parsed Responses history is invalid."))?;
        let is_good = !marker.group_id.is_empty()
            && !marker.response_id.is_empty()
            && marker.index < marker.count;
        if is_good {
            Ok((id, marker))
        } else {
            Err(invalid("Stored parsed Responses history is invalid."))
        }
    };
    state.into_iter().map(entry).collect()
}

impl History<'_> {
    /// Reads what the model has to see before the input. `session` is the one that the turn goes on with.
    pub(super) async fn read(&self, session: Option<&Session>) -> Result<Past> {
        let owner = &self.exchange.owner;
        let ids = &self.exchange.history;
        let items = if ids.is_empty() {
            Vec::new()
        } else {
            of_store(self.store.items(owner, ids).await)?
        };
        let items: Vec<JsonMap> = items.into_iter().flatten().collect();
        let (items, rejected, boundary) = self.without_uncommitted(items, session).await?;
        let mut parsed = parsed(session)?;
        let ids: HashSet<&str> = items.iter().filter_map(|item| text(item, "id")).collect();
        parsed.retain(|id, _| ids.contains(id.as_str()));
        let items = self.accepted(items, &parsed)?;
        let answered = super::decisions::answered(session)?;
        Ok(Past {
            messages: self.messages(&items, &parsed, &answered)?,
            rejected,
            boundary,
            parsed,
        })
    }

    async fn ids(&self, answer: Option<&str>, conversation: Option<&str>) -> Result<Vec<String>> {
        let owner = &self.exchange.owner;
        of_store(self.store.history(owner, answer, conversation, None).await)
    }

    /// The last `count` items of these.
    async fn last(&self, ids: Vec<String>, count: usize) -> Result<Vec<JsonMap>> {
        let mut ids = ids;
        let ids = ids.split_off(ids.len().saturating_sub(count));
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let items = of_store(self.store.items(&self.exchange.owner, &ids).await)?;
        Ok(items.into_iter().flatten().collect())
    }

    /// Takes out the items of turns that failed. The second value are their ids, the third one is the new end of the conversation.
    async fn without_uncommitted(
        &self,
        items: Vec<JsonMap>,
        session: Option<&Session>,
    ) -> Result<(Vec<JsonMap>, Option<BTreeSet<String>>, Option<String>)> {
        let state = |key: &str| match session {
            Some(session) => value(session, key),
            None => Ok(None),
        };
        let rejected = state(REJECTED)?.unwrap_or_else(|| json!([]));
        let mut rejected: BTreeSet<String> = serde_json::from_value(rejected)
            .map_err(|_| invalid("Stored rejected Responses history state is invalid."))?;
        let Some(conversation) = self.exchange.conversation.as_deref() else {
            let previous = self.exchange.previous.as_deref();
            let Some(previous) = previous.filter(|_| !rejected.is_empty()) else {
                return Ok((items, None, None));
            };
            let mut ids = self.ids(Some(previous), None).await?;
            ids.retain(|id| !rejected.contains(id));
            return Ok((self.last(ids, items.len()).await?, None, None));
        };
        let mark = |key: &str, text: &'static str| match state(key)? {
            None => Ok(None),
            Some(Value::String(id)) if !id.is_empty() => Ok(Some(id)),
            Some(_) => Err(invalid(text)),
        };
        let committed = mark(COMMITTED, "Stored Responses conversation head is invalid.")?;
        if committed.is_none() && items.is_empty() {
            return Ok((items, None, None));
        }
        let boundary = mark(BOUNDARY, "Stored Responses history boundary is invalid.")?;
        let current: &[String] = if self.exchange.mode.stored {
            &self.exchange.item_ids
        } else {
            &[]
        };
        let (known, all) = match &committed {
            None => (None, self.ids(None, Some(conversation)).await?),
            Some(id) => {
                let known = self.ids(Some(id), None);
                let all = self.ids(None, Some(conversation));
                let (known, all) = tokio::try_join!(known, all)?;
                (Some(known), all)
            }
        };
        let end = known.as_ref().and_then(|known| {
            let known: HashSet<&String> = known.iter().collect();
            let is_accepted = |id: &String| known.contains(id) || Some(id) == boundary.as_ref();
            all.iter().rposition(is_accepted)
        });
        if end.is_none() && known.is_some_and(|known| !known.is_empty() || boundary.is_some()) {
            return Err(invalid(
                "Cannot determine the committed Responses history boundary.",
            ));
        }
        let accepted = end.map_or(0, |end| end + 1);
        let current: HashSet<&String> = current.iter().collect();
        let later = all.iter().skip(accepted);
        rejected.extend(later.filter(|id| !current.contains(id)).cloned());
        let last = self.exchange.item_ids.last();
        let last = last.filter(|_| self.exchange.mode.stored).cloned();
        let next = last.or_else(|| all.get(end?).cloned());
        if rejected.is_empty() {
            return Ok((items, None, next));
        }
        let mut ids = all;
        ids.truncate(accepted);
        ids.retain(|id| !rejected.contains(id));
        let items = self.last(ids, items.len()).await?;
        Ok((items, Some(rejected), next))
    }

    /// Takes out stored input that this host would refuse today. What the host wrote itself has the id of an answer.
    fn accepted(&self, items: Vec<JsonMap>, parsed: &AllParsed) -> Result<Vec<JsonMap>> {
        let is_output = |item: &JsonMap| filled(item, "response_id").is_some();
        let marker = |item: &JsonMap| parsed.get(text(item, "id")?);
        if self.has_parser {
            let is_accepted = |item: &JsonMap| {
                let is_question = kind_of(item) == "message" && text(item, "role") == Some("user");
                let is_accepted = is_output(item) || marker(item).is_some() || is_question;
                if !is_accepted {
                    tracing::warn!(
                        "Skipped a stored Responses input item that the input parser did not accept."
                    );
                }
                is_accepted
            };
            return Ok(items.into_iter().filter(is_accepted).collect());
        }
        check_groups(&items, parsed)?;
        let mut refused = HashSet::new();
        let mut accepted = Vec::with_capacity(items.len());
        for item in items {
            if is_output(&item) || check_default(&item).is_ok() {
                accepted.push(item);
                continue;
            }
            tracing::warn!(
                "Skipped a stored Responses input item that the default input policy rejects."
            );
            refused.extend(marker(&item).map(|marker| marker.group_id.clone()));
        }
        // The messages of a group belong together.
        accepted.retain(|item| {
            is_output(item) || marker(item).is_none_or(|it| !refused.contains(&it.group_id))
        });
        Ok(accepted)
    }

    fn messages(
        &self,
        items: &[JsonMap],
        parsed: &AllParsed,
        answered: &BTreeMap<String, String>,
    ) -> Result<Vec<Message>> {
        let is_unknown = |item: &JsonMap| {
            let is_question = kind_of(item) == "message" && text(item, "role") == Some("user");
            is_question && text(item, "id").is_none_or(|id| !parsed.contains_key(id))
        };
        if self.has_parser && items.iter().any(is_unknown) {
            return Err(invalid(
                "Host-managed history contains an input from before parsed-history tracking. Start a new conversation to avoid \
                 replaying the original input.",
            ));
        }
        check_groups(items, parsed)?;
        let mut messages = Vec::with_capacity(items.len());
        for item in items {
            let marker = text(item, "id").and_then(|id| parsed.get(id));
            match marker {
                None => {
                    let item = std::slice::from_ref(item);
                    messages.extend(history_messages(item, answered)?);
                }
                Some(marker) if marker.index == 0 => {
                    let saved = marker.messages.clone();
                    messages.extend(saved.ok_or_else(|| {
                        invalid("Stored parsed Responses history is incomplete.")
                    })?);
                }
                Some(_) => {}
            }
        }
        Ok(messages)
    }
}

/// Each parsed input must be there with all its items.
fn check_groups(items: &[JsonMap], parsed: &AllParsed) -> Result<()> {
    let mut groups: HashMap<&str, (usize, BTreeSet<usize>, usize)> = HashMap::new();
    let markers = items
        .iter()
        .filter_map(|item| parsed.get(text(item, "id")?));
    for marker in markers {
        let group = groups.entry(marker.group_id.as_str());
        let (count, places, seen) = group.or_insert((marker.count, BTreeSet::new(), 0));
        if *count == marker.count {
            places.insert(marker.index);
        }
        *seen += 1;
    }
    let is_whole = |(count, places, seen): &(usize, BTreeSet<usize>, usize)| {
        places.len() == *count && seen == count
    };
    if groups.values().all(is_whole) {
        return Ok(());
    }
    Err(invalid(
        "A parsed input turn is only partially present in host-managed history. Increase max_history_items or start a new conversation.",
    ))
}

impl Past {
    /// Writes into the session what this turn found out, and what the parser made of the new input.
    pub(super) fn remember(
        &mut self,
        session: &Session,
        exchange: &Exchange,
        messages: Option<&[Message]>,
    ) -> Result<()> {
        if let Some(rejected) = &self.rejected {
            session.set(REJECTED, json!(rejected));
        }
        if let Some(boundary) = &self.boundary {
            session.set(BOUNDARY, json!(boundary));
        }
        if let Some(messages) = messages {
            self.add(exchange, messages)?;
        }
        if !self.parsed.is_empty() || session.contains(PARSED) {
            let parsed = serde_json::to_value(&self.parsed);
            let parsed = parsed.map_err(|error| Failure::internal(error.into()))?;
            session.set(PARSED, parsed);
        }
        Ok(())
    }

    fn add(&mut self, exchange: &Exchange, messages: &[Message]) -> Result<()> {
        let ids = &exchange.item_ids;
        if ids.is_empty() && !messages.is_empty() {
            return Err(invalid(
                "Host-managed history cannot retain parsed messages without a stored Responses input item. Supply an input item or \
                 use history_source='agent_managed'.",
            ));
        }
        let group = Uuid::new_v4().simple().to_string();
        for (index, id) in ids.iter().enumerate() {
            let marker = Parsed {
                group_id: group.clone(),
                response_id: exchange.id.to_string(),
                index,
                count: ids.len(),
                messages: (index == 0).then(|| messages.to_vec()),
            };
            self.parsed.insert(id.clone(), marker);
        }
        Ok(())
    }
}

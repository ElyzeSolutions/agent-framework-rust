//! One answer of the protocol: its object, its items and its events.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::sse;
use serde_json::{Value, json};

use crate::clean::{PRIVATE, clean_map, cleaned};
use crate::ids;

/// The items of an answer. Somebody who asks for the answer meanwhile reads them too.
#[derive(Debug, Clone, Default)]
pub(crate) struct Items(Arc<Mutex<List>>);

#[derive(Debug, Default)]
struct List {
    all: Vec<Value>,
    /// Only so many items are for a reader, because the state behind the others is not saved yet.
    shown: Option<usize>,
}

impl Items {
    fn lock(&self) -> MutexGuard<'_, List> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The items with the notes of the host.
    pub(crate) fn all(&self) -> Vec<Value> {
        self.lock().all.clone()
    }

    /// The items for the caller.
    pub(crate) fn public(&self) -> Vec<Value> {
        let list = self.lock();
        let shown = list.shown.unwrap_or(list.all.len());
        list.all.iter().take(shown).map(cleaned).collect()
    }

    fn put(&self, index: usize, item: JsonMap) {
        let items = &mut self.lock().all;
        match items.get_mut(index) {
            Some(place) => *place = Value::Object(item),
            None => items.push(Value::Object(item)),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.lock().all.len()
    }

    fn has(&self, id: &str) -> bool {
        let is_same = |item: &Value| item.get("id").and_then(Value::as_str) == Some(id);
        self.lock().all.iter().any(is_same)
    }

    fn set(&self, items: Vec<Value>) {
        *self.lock() = List {
            all: items,
            shown: None,
        };
    }

    /// Hides each new item until `show`.
    fn hide_new(&self) {
        let mut list = self.lock();
        list.shown = Some(list.all.len());
    }

    fn show(&self) {
        self.lock().shown = None;
    }

    fn remove_hidden(&self) {
        let mut list = self.lock();
        if let Some(shown) = list.shown.take() {
            list.all.truncate(shown);
        }
    }
}

/// What each answer has from its request.
#[derive(Debug, Clone, Default)]
pub(crate) struct Head {
    /// The id of the answer.
    pub(crate) id: String,
    /// The agent that the caller named.
    pub(crate) agent: Option<Value>,
    pub(crate) session_id: String,
    pub(crate) conversation_id: Option<String>,
    pub(crate) previous_id: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) metadata: Option<Value>,
    pub(crate) background: Option<bool>,
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_secs()
}

impl Head {
    fn agent(&self) -> Value {
        let agent = self.agent.clone();
        agent.unwrap_or_else(|| json!({"type": "agent_reference", "name": "server-default-agent"}))
    }

    /// The object of a new answer, without its output.
    fn object(&self) -> JsonMap {
        let mut object = JsonMap::new();
        let mut set = |key: &str, value: Value| object.insert(key.to_owned(), value);
        set("id", json!(self.id));
        set("response_id", json!(self.id));
        set("object", json!("response"));
        set("created_at", json!(now()));
        set("status", json!("in_progress"));
        set("error", Value::Null);
        set("incomplete_details", Value::Null);
        set("instructions", Value::Null);
        set("parallel_tool_calls", json!(false));
        set("agent_reference", self.agent());
        set("agent_session_id", json!(self.session_id));
        if let Some(model) = &self.model {
            set("model", json!(model));
        }
        if let Some(metadata) = &self.metadata {
            set("metadata", metadata.clone());
        }
        if let Some(background) = self.background {
            set("background", json!(background));
        }
        if let Some(id) = &self.previous_id {
            set("previous_response_id", json!(id));
        }
        if let Some(id) = &self.conversation_id {
            set("conversation", json!({"id": id}));
        }
        object
    }
}

/// Writes an answer. Its events collect here until somebody takes them.
#[derive(Debug)]
pub(crate) struct Answer {
    head: Head,
    /// Everything except the output and the notes of the host.
    object: JsonMap,
    items: Items,
    /// The notes of the host. The store has them, the caller never sees them.
    pub(crate) notes: JsonMap,
    /// The store had something else in the place of the notes.
    pub(crate) has_damaged_notes: bool,
    sequence: u64,
    events: Vec<String>,
    wants_events: bool,
}

/// The state of an answer before a part that is not saved yet.
#[derive(Debug)]
pub(crate) struct Held {
    notes: JsonMap,
    sequence: u64,
    events: usize,
}

/// How an answer ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum End {
    Completed,
    /// With the reason, when there is one.
    Incomplete(Option<String>),
    Failed {
        code: String,
        message: String,
    },
    Cancelled,
    /// The server ends, and the answer goes on after its next start.
    Paused,
}

impl Answer {
    /// A new answer. Without `wants_events` nobody reads its events, so it writes none.
    pub(crate) fn new(head: Head, wants_events: bool) -> Self {
        Self {
            object: head.object(),
            head,
            items: Items::default(),
            notes: JsonMap::new(),
            has_damaged_notes: false,
            sequence: 0,
            events: Vec::new(),
            wants_events,
        }
    }

    /// Goes on with an answer that the store has.
    pub(crate) fn restored(head: Head, mut stored: JsonMap, wants_events: bool) -> Self {
        let mut answer = Self::new(head, wants_events);
        match stored.remove(PRIVATE) {
            Some(Value::Object(notes)) => answer.notes = notes,
            None | Some(Value::Null) => {}
            Some(_) => answer.has_damaged_notes = true,
        }
        if let Some(Value::Array(output)) = stored.remove("output") {
            answer.items.set(output);
        }
        clean_map(&mut stored);
        // The request comes again, and the store has the metadata of the first time.
        if !stored.contains_key("metadata") {
            answer.object.remove("metadata");
        }
        answer.object.extend(stored);
        answer
    }

    /// Takes the output and the notes of another state of the same answer. What `is_own` names stays as it is.
    pub(crate) fn go_back_to(&mut self, mut saved: JsonMap, is_own: impl Fn(&str) -> bool) {
        let mut notes = match saved.remove(PRIVATE) {
            Some(Value::Object(notes)) => notes,
            None | Some(Value::Null) => JsonMap::new(),
            Some(_) => {
                self.has_damaged_notes = true;
                return;
            }
        };
        let own = std::mem::take(&mut self.notes);
        notes.extend(own.into_iter().filter(|(name, _)| is_own(name)));
        self.notes = notes;
        let output = match saved.remove("output") {
            Some(Value::Array(output)) => output,
            _ => Vec::new(),
        };
        self.items.set(output);
    }

    /// Hides everything that comes from now on, until [`release`](Self::release) or [`undo`](Self::undo).
    pub(crate) fn hold(&self) -> Held {
        self.items.hide_new();
        Held {
            notes: self.notes.clone(),
            sequence: self.sequence,
            events: self.events.len(),
        }
    }

    /// Everything is saved, so readers can see it.
    pub(crate) fn release(&self) {
        self.items.show();
    }

    /// Nothing of it happened.
    pub(crate) fn undo(&mut self, held: Held) {
        self.items.remove_hidden();
        self.notes = held.notes;
        self.sequence = held.sequence;
        self.events.truncate(held.events);
    }

    pub(crate) fn id(&self) -> &str {
        &self.head.id
    }

    pub(crate) const fn items(&self) -> &Items {
        &self.items
    }

    /// Everything except the output.
    pub(crate) const fn object(&self) -> &JsonMap {
        &self.object
    }

    /// True when an item has this id already.
    pub(crate) fn has_item(&self, id: &str) -> bool {
        self.items.has(id)
    }

    /// A new id for an item of this type.
    pub(crate) fn new_id(&self, prefix: &str) -> String {
        ids::new_id(prefix, &self.head.id)
    }

    /// Takes the events that are new, each in the form of server-sent events.
    pub(crate) fn take_events(&mut self) -> Vec<String> {
        std::mem::take(&mut self.events)
    }

    /// Writes an event.
    pub(crate) fn event<const N: usize>(
        &mut self,
        name: &str,
        fields: impl FnOnce() -> [(&'static str, Value); N],
    ) {
        if !self.wants_events {
            return;
        }
        let mut data = JsonMap::new();
        data.insert("type".to_owned(), Value::from(name));
        data.insert("sequence_number".to_owned(), Value::from(self.sequence));
        self.sequence += 1;
        data.extend(fields().map(|(key, value)| (key.to_owned(), value)));
        // JSON values always have a text.
        self.events
            .push(sse::event(name, &data).unwrap_or_default());
    }

    fn stamped(&self, mut item: JsonMap) -> JsonMap {
        item.entry("response_id")
            .or_insert_with(|| Value::from(self.head.id.clone()));
        item.entry("agent_reference")
            .or_insert_with(|| self.head.agent());
        item
    }

    /// Begins an item and gives its place.
    pub(crate) fn begin(&mut self, item: JsonMap) -> usize {
        let index = self.items.len();
        let item = self.stamped(item);
        self.event("response.output_item.added", || {
            [("output_index", json!(index)), ("item", json!(item))]
        });
        self.items.put(index, item);
        index
    }

    /// Writes the last form of an item, with the notes of the host.
    pub(crate) fn finish(&mut self, index: usize, item: JsonMap, notes: JsonMap) {
        let mut item = self.stamped(item);
        self.event("response.output_item.done", || {
            [("output_index", json!(index)), ("item", json!(item))]
        });
        if !notes.is_empty() {
            item.insert(PRIVATE.to_owned(), Value::Object(notes));
        }
        self.items.put(index, item);
    }

    /// Writes an item that is complete.
    pub(crate) fn put(&mut self, item: JsonMap, notes: JsonMap) {
        let index = self.begin(item.clone());
        self.finish(index, item, notes);
    }

    /// The answer as the caller sees it.
    pub(crate) fn public(&self) -> Value {
        let mut object = self.object.clone();
        object.insert("output".to_owned(), Value::Array(self.items.public()));
        Value::Object(object)
    }

    /// The answer as the store keeps it.
    pub(crate) fn stored(&self) -> JsonMap {
        let mut object = self.object.clone();
        object.insert("output".to_owned(), Value::Array(self.items.all()));
        if !self.notes.is_empty() {
            object.insert(PRIVATE.to_owned(), Value::Object(self.notes.clone()));
        }
        object
    }

    fn snapshot_event(&mut self, name: &str) {
        if self.wants_events {
            let response = self.public();
            self.event(name, || [("response", response)]);
        }
    }

    /// Writes the two events at the start.
    pub(crate) fn start(&mut self) {
        self.snapshot_event("response.created");
        self.snapshot_event("response.in_progress");
    }

    /// Sets how the answer ended, without an event.
    pub(crate) fn set_end(&mut self, end: &End, usage: Option<Value>) {
        let (status, error, details) = match end {
            End::Completed => ("completed", Value::Null, Value::Null),
            End::Incomplete(reason) => {
                let details = reason.as_ref();
                let details = details.map_or(Value::Null, |reason| json!({"reason": reason}));
                ("incomplete", Value::Null, details)
            }
            End::Failed { code, message } => {
                let error = json!({"code": code, "message": message});
                ("failed", error, Value::Null)
            }
            End::Cancelled => ("cancelled", Value::Null, Value::Null),
            End::Paused => return,
        };
        if *end == End::Cancelled {
            self.items.set(Vec::new());
        }
        let done = matches!(end, End::Completed).then(now);
        let mut set = |key: &str, value: Value| self.object.insert(key.to_owned(), value);
        set("status", Value::from(status));
        set("error", error);
        set("incomplete_details", details);
        set("completed_at", json!(done));
        set("usage", usage.unwrap_or(Value::Null));
    }

    /// Writes the last event.
    pub(crate) fn end_event(&mut self) {
        let status = self.status();
        // The protocol has no event for a cancelled answer.
        let name = match status {
            "completed" => "response.completed",
            "incomplete" => "response.incomplete",
            _ => "response.failed",
        };
        self.snapshot_event(name);
    }

    pub(crate) fn status(&self) -> &str {
        let status = self.object.get("status").and_then(Value::as_str);
        status.unwrap_or("in_progress")
    }

    /// How many items the output has.
    pub(crate) fn output_len(&self) -> usize {
        self.items.len()
    }
}

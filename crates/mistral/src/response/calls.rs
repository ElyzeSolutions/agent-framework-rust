//! The calls of tools.
//!
//! In a stream a call comes in pieces, and the pieces of two calls can come in turns. Often only the first piece has the id and the
//! name. So a call goes to the reader when it is complete: when the answer ends, or when another call takes its place.

use std::collections::{BTreeMap, HashMap};

use agent_framework_core::types::{Arguments, Content, MergeMode};
use serde_json::Value;

/// The call in an answer that comes in one piece.
pub(super) fn whole(value: &Value) -> Option<Content> {
    Some(Piece::read(value)?.into_content())
}

/// A call, or a piece of it.
struct Piece {
    index: Option<i64>,
    id: Option<String>,
    name: String,
    arguments: Option<Arguments>,
}

impl Piece {
    fn read(value: &Value) -> Option<Self> {
        let function = value.get("function").filter(|value| value.is_object())?;
        // Some models write the word instead of nothing.
        let id = super::text(value, "id").filter(|id| *id != "null");
        Some(Self {
            index: value.get("index").and_then(Value::as_i64),
            id: id.map(str::to_owned),
            name: super::field(function, "name").unwrap_or_default(),
            arguments: match function.get("arguments") {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => Some(Arguments::Text(text.clone())),
                Some(Value::Object(map)) => Some(Arguments::Map(map.clone())),
                Some(other) => Some(Arguments::Text(other.to_string())),
            },
        })
    }

    fn keys(&self) -> impl Iterator<Item = Key> + use<> {
        let keys = [self.index.map(Key::Index), self.id.clone().map(Key::Id)];
        keys.into_iter().flatten()
    }

    fn add(&mut self, piece: Self) {
        self.index = self.index.or(piece.index);
        if piece.id.is_some() {
            self.id = piece.id;
        }
        if self.name.is_empty() {
            self.name = piece.name;
        }
        match (&mut self.arguments, piece.arguments) {
            (_, None) => {}
            (Some(Arguments::Text(old)), Some(Arguments::Text(new))) => old.push_str(&new),
            (Some(Arguments::Map(old)), Some(Arguments::Map(new))) => old.extend(new),
            (old, new) => *old = new,
        }
    }

    fn into_content(self) -> Content {
        // The result must find its call, so a call without an id gets one in the form of Mistral.
        let id = self.id.unwrap_or_else(|| {
            let id = uuid::Uuid::new_v4().simple().to_string();
            id.chars().take(9).collect()
        });
        let arguments = self.arguments.unwrap_or(Arguments::Text(String::new()));
        Content::function_call(id, self.name, arguments)
    }
}

/// How a later piece finds its call.
#[derive(PartialEq, Eq, Hash)]
enum Key {
    Index(i64),
    Id(String),
}

/// The calls of a stream that can still grow.
#[derive(Default)]
pub(super) struct OpenCalls {
    /// The calls in the order in which they began.
    calls: BTreeMap<u64, Piece>,
    places: HashMap<Key, u64>,
    count: u64,
}

impl OpenCalls {
    /// Adds a piece. When it begins a new call at the place of another one, the other one is complete.
    pub(super) fn add(&mut self, value: &Value) -> Option<Content> {
        let piece = Piece::read(value)?;
        let place = self.place(&piece);
        let open = place.and_then(|place| Some((place, self.calls.get_mut(&place)?)));
        let is_same = |open: &Piece| {
            let ids = open.id.as_ref().zip(piece.id.as_ref());
            ids.is_none_or(|(one, other)| one == other)
        };
        match open {
            Some((place, open)) if is_same(open) => {
                // The id or the number can come late, and the next piece can have only this one.
                self.places.extend(piece.keys().map(|key| (key, place)));
                open.add(piece);
                None
            }
            _ => {
                let finished = place.and_then(|place| self.calls.remove(&place));
                self.begin(piece);
                finished.map(complete)
            }
        }
    }

    /// The answer ended, so all calls are complete.
    pub(super) fn finish(&mut self) -> Vec<Content> {
        self.places.clear();
        let calls = std::mem::take(&mut self.calls);
        calls.into_values().map(complete).collect()
    }

    fn place(&self, piece: &Piece) -> Option<u64> {
        let by_id = || self.places.get(&Key::Id(piece.id.clone()?)).copied();
        match piece.index {
            // A call that has no number yet can get it now. Two calls with different numbers stay two, also with one id.
            Some(index) => self.places.get(&Key::Index(index)).copied().or_else(|| {
                let has_no_index =
                    |place: &u64| self.calls.get(place).is_some_and(|it| it.index.is_none());
                by_id().filter(has_no_index)
            }),
            None if piece.id.is_some() => by_id(),
            // Without both it can only belong to the last call.
            None => self.calls.last_key_value().map(|(place, _)| *place),
        }
    }

    fn begin(&mut self, piece: Piece) {
        self.count += 1;
        self.places
            .extend(piece.keys().map(|key| (key, self.count)));
        self.calls.insert(self.count, piece);
    }
}

fn complete(call: Piece) -> Content {
    call.into_content().with_merge_mode(MergeMode::Replace)
}

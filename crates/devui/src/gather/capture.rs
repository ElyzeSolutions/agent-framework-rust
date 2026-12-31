//! Finds the id of a response in the bytes that go by, without keeping the whole answer.

use std::fmt;

use serde::de::{DeserializeSeed, Deserializer as _, IgnoredAny, MapAccess, Visitor};
use serde_json::Value;

/// The most bytes of a line, or of an answer, that this module looks at.
const LONGEST: usize = 64 * 1024;

/// The ids that an object has.
#[derive(Default)]
struct Ids {
    /// `id`.
    own: Option<String>,
    /// `response.id`.
    nested: Option<String>,
}

/// Reads one object and writes down the ids as soon as they are complete.
struct Reader<'a> {
    ids: &'a mut Ids,
    is_nested: bool,
}

impl<'de> DeserializeSeed<'de> for Reader<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, input: D) -> Result<(), D::Error> {
        input.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Reader<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(name) = map.next_key::<String>()? {
            match name.as_str() {
                "id" => {
                    let id = map.next_value::<Value>()?;
                    let id = id.as_str().map(str::to_owned);
                    if self.is_nested {
                        self.ids.nested = id;
                    } else {
                        self.ids.own = id;
                    }
                }
                "response" if !self.is_nested => {
                    let ids = &mut *self.ids;
                    map.next_value_seed(Nested(ids))?;
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(())
    }
}

/// The value of `response`. It can be something else than an object.
struct Nested<'a>(&'a mut Ids);

impl<'de> DeserializeSeed<'de> for Nested<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, input: D) -> Result<(), D::Error> {
        let reader = Reader {
            ids: self.0,
            is_nested: true,
        };
        input.deserialize_any(reader)
    }
}

/// The ids of an object. The end can be cut away, but the part that is here must be right.
fn ids(bytes: &[u8], is_whole: bool) -> Option<Ids> {
    let mut ids = Ids::default();
    let mut input = serde_json::Deserializer::from_slice(bytes);
    let reader = Reader {
        ids: &mut ids,
        is_nested: false,
    };
    let read = input.deserialize_any(reader).and_then(|()| input.end());
    match read {
        Ok(()) => Some(ids),
        Err(error) if error.is_eof() && !is_whole => Some(ids),
        Err(_) => None,
    }
}

/// Reads the id of the response from a stream of events. The first one counts.
#[derive(Debug, Default)]
pub struct EventCapture {
    line: Vec<u8>,
    /// The line is too long, and its start was read already.
    is_skipping: bool,
    id: Option<String>,
}

impl EventCapture {
    /// The id, when it went by.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Reads the next part.
    pub fn read(&mut self, part: &[u8]) {
        for piece in part.split_inclusive(|byte| *byte == b'\n') {
            if self.id.is_some() {
                return;
            }
            let (line, has_end) = match piece.strip_suffix(b"\n") {
                Some(line) => (line, true),
                None => (piece, false),
            };
            if !self.is_skipping {
                let room = LONGEST - self.line.len();
                let taken = line.get(..room).unwrap_or(line);
                self.line.extend_from_slice(taken);
                let is_cut = taken.len() < line.len();
                if is_cut || has_end {
                    self.id = event_id(&self.line, !is_cut);
                    self.line.clear();
                    self.is_skipping = is_cut;
                }
            }
            if has_end {
                self.is_skipping = false;
            }
        }
    }
}

fn event_id(line: &[u8], is_whole: bool) -> Option<String> {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let data = line.strip_prefix(b"data:")?;
    let ids = ids(data, is_whole)?;
    // Other events have an id of their own.
    let own = ids.own.filter(|id| id.starts_with("resp_"));
    ids.nested.or(own).filter(|id| !id.is_empty())
}

/// Reads the id of the response from the start of a whole answer.
#[derive(Debug, Default)]
pub struct AnswerCapture {
    start: Vec<u8>,
    is_cut: bool,
}

impl AnswerCapture {
    /// Reads the next part.
    pub fn read(&mut self, part: &[u8]) {
        let room = LONGEST - self.start.len();
        let taken = part.get(..room).unwrap_or(part);
        self.start.extend_from_slice(taken);
        self.is_cut |= taken.len() < part.len();
    }

    /// The id, after the last part.
    #[must_use]
    pub fn finish(&self) -> Option<String> {
        let ids = ids(&self.start, !self.is_cut)?;
        ids.own.filter(|id| !id.is_empty())
    }
}

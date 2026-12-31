//! What has room in the status of a run.
//!
//! A host refuses a status that is too large, and then it ends the run. So a large question loses its data here, and never its id: a
//! caller can answer it all the same.

use std::cmp::Reverse;
use std::io;

use agent_framework_workflows::{DataType, DataValue, RequestInfo, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::wire::Inside;

/// Room for the names of the fields, the state and the numbers.
const FRAME: usize = 512;
/// Room for a comma, or for a colon with an empty text and a comma.
const COMMA: usize = 2;
const EMPTY: usize = 8;
/// How many characters of a text stay.
const START: usize = 200;

/// The most bytes that a host takes as the status of a run.
///
/// When the open requests are too large for it, the largest ones have [`CutData`] in the place of their question. The frame of a status
/// needs about 500 bytes, so give at least 1 KiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StatusLimit {
    /// Bytes of JSON in UTF-8.
    Utf8(usize),
    /// Bytes of JSON in UTF-16, so two or four for each character.
    Utf16(usize),
}

impl Default for StatusLimit {
    /// 512 KiB in UTF-8. The scheduler saves the status with each turn, and it has a limit for one.
    fn default() -> Self {
        Self::Utf8(512 * 1024)
    }
}

impl StatusLimit {
    /// The bytes for events, requests and inner workflows.
    pub(super) const fn room(self) -> usize {
        let (Self::Utf8(bytes) | Self::Utf16(bytes)) = self;
        bytes.saturating_sub(FRAME)
    }

    /// The bytes of the JSON text.
    pub(super) fn size(self, value: &impl Serialize) -> usize {
        let mut counter = Counter {
            is_wide: matches!(self, Self::Utf16(_)),
            count: 0,
        };
        let is_json = serde_json::to_writer(&mut counter, value).is_ok();
        if is_json { counter.count } else { usize::MAX }
    }

    /// The bytes of a value in a list.
    pub(super) fn item(self, value: &impl Serialize) -> usize {
        self.size(value).saturating_add(COMMA)
    }
}

/// Counts a text and keeps nothing of it.
struct Counter {
    is_wide: bool,
    count: usize,
}

impl io::Write for Counter {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        self.count += if self.is_wide {
            // The first byte of a character says how long it is in UTF-16.
            let bytes = text.iter().map(|byte| match byte {
                0x80..=0xBF => 0,
                0xF0..=0xFF => 4,
                _ => 2,
            });
            bytes.sum()
        } else {
            text.len()
        };
        Ok(text.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Stands in the status for a question that has no room there.
///
/// It is not the question, so let nobody decide with it alone. The run still has the whole question, and the request takes an answer as
/// always.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CutData {
    /// The type of the question.
    pub data_type: DataType,
    /// The bytes of the question as JSON, as the host counts them.
    pub size: usize,
    /// The first characters of a question that is a text. It is empty for each other type.
    pub start: String,
}

impl WorkflowData for CutData {
    fn data_type() -> DataType {
        DataType::named("cut_data")
    }
}

/// The part of the requests and of the inner workflows that has room.
pub(super) struct Fit {
    pub(super) requests: Vec<Value>,
    pub(super) requests_hidden: usize,
    pub(super) inside: Inside,
    pub(super) inside_hidden: usize,
    /// The bytes that the events can have.
    pub(super) left: usize,
}

impl Fit {
    pub(super) fn new(limit: StatusLimit, requests: &[RequestInfo], inside: &Inside) -> Self {
        let room = limit.room();
        let mut entries: Vec<Entry> = requests.iter().map(|one| Entry::new(limit, one)).collect();
        // The inner workflows have at least one half, because they can have requests, too.
        let for_inside = room.saturating_sub(total(&entries)).max(room / 2);
        let (inside, inside_hidden, used) = fit_inside(limit, inside, for_inside);
        let room = room.saturating_sub(used);
        let requests_hidden = fit_requests(limit, &mut entries, room);
        Self {
            left: room.saturating_sub(total(&entries)),
            requests: entries.into_iter().map(|entry| entry.value).collect(),
            requests_hidden,
            inside,
            inside_hidden,
        }
    }
}

/// A request as the status shows it.
struct Entry<'a> {
    request: &'a RequestInfo,
    value: Value,
    size: usize,
}

impl<'a> Entry<'a> {
    fn new(limit: StatusLimit, request: &'a RequestInfo) -> Self {
        // It was JSON already when it came out of its step.
        let value = serde_json::to_value(request).unwrap_or_default();
        Self {
            request,
            size: limit.item(&value),
            value,
        }
    }

    /// Takes the data away, when the request is smaller without it.
    fn cut(&mut self, limit: StatusLimit, start: usize) {
        let data = &self.request.data;
        let json = data.to_json().unwrap_or_default();
        let text = json.as_str().unwrap_or_default();
        let cut = CutData {
            data_type: data.data_type().clone(),
            size: limit.size(&json),
            start: text.chars().take(start).collect(),
        };
        let mut request = self.request.clone();
        request.data = DataValue::new(cut);
        let cut = serde_json::to_value(request).unwrap_or_default();
        let size = limit.item(&cut);
        if size < self.size {
            (self.value, self.size) = (cut, size);
        }
    }
}

fn total(entries: &[Entry]) -> usize {
    let sizes = entries.iter().map(|entry| entry.size);
    sizes.fold(0, usize::saturating_add)
}

/// Cuts the largest requests until all have room, and gives the number of those that have none. A request without room hides no other one,
/// and it comes back when others have their answers.
fn fit_requests(limit: StatusLimit, entries: &mut Vec<Entry>, room: usize) -> usize {
    for start in [START, 0] {
        let mut left = total(entries);
        let mut order: Vec<&mut Entry> = entries.iter_mut().collect();
        order.sort_by_key(|entry| Reverse(entry.size));
        for entry in order {
            if left <= room {
                return 0;
            }
            left = left.saturating_sub(entry.size);
            entry.cut(limit, start);
            left = left.saturating_add(entry.size);
        }
    }
    let (all, mut used) = (entries.len(), 0_usize);
    entries.retain(|entry| {
        let with_it = used.saturating_add(entry.size);
        let has_room = with_it <= room;
        if has_room {
            used = with_it;
        }
        has_room
    });
    all.saturating_sub(entries.len())
}

/// Gives the inner workflows that have room, the number of the others, and the bytes. A client computes the instance of an inner
/// workflow, so without room only its number stays.
fn fit_inside(limit: StatusLimit, inside: &Inside, room: usize) -> (Inside, usize, usize) {
    let whole = limit.size(inside);
    if whole <= room {
        return (inside.clone(), 0, whole);
    }
    let (mut kept, mut hidden, mut used) = (Inside::new(), 0, 0);
    for (executor, runs) in inside {
        for number in runs.keys() {
            let mut more = limit.size(number).saturating_add(EMPTY);
            if !kept.contains_key(executor) {
                more = more.saturating_add(limit.size(executor).saturating_add(EMPTY));
            }
            let with_it = more.saturating_add(used);
            if with_it > room {
                hidden += 1;
                continue;
            }
            used = with_it;
            let kept = kept.entry(executor.clone()).or_default();
            kept.insert(number.clone(), String::new());
        }
    }
    (kept, hidden, used)
}

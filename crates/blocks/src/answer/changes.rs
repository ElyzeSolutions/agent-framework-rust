//! What happened to an answer, and the shortest way to tell it to a reader.

use serde::{Deserialize, Serialize};

use super::size::{self, FRAME};
use super::{Answer, Phase};
use crate::{End, Kind};

/// The start value for the length of the JSON of a [`Changes`].
const LIMIT: usize = 60_000;
/// A name has at most 100 characters and a label 999, and a character needs at most 6 units.
const LOWEST: usize = 8_000;

/// Why blocks go away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Reason {
    /// The final text is different.
    Rewritten,
    /// A check did not accept it.
    Refused,
}

/// One change for a reader.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Edit {
    /// A part starts. A number that the reader knows already gets another phase.
    Part {
        /// The number of the part.
        part: usize,
        /// What its text is for.
        phase: Phase,
    },
    /// A block starts.
    Open {
        /// The number of the block.
        block: u64,
        /// The part that it belongs to.
        part: usize,
        /// What the block is.
        kind: Kind,
        /// The language of the code, or the registered name of a [`Kind::Whole`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Text that comes after the text that the block has already.
    Text {
        /// The number of the block.
        block: u64,
        /// The new text.
        text: String,
    },
    /// The block is finished.
    Close {
        /// The number of the block.
        block: u64,
        /// How it ended.
        end: End,
        /// The labels that a [`Kind::Definition`] gives a target to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        defines: Vec<String>,
        /// Whether a [`Kind::Whole`] can be used.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        valid: Option<bool>,
    },
    /// This block and all blocks after it go away.
    Withdraw {
        /// The number of the first block.
        block: u64,
        /// Why.
        reason: Reason,
    },
}

/// Some changes that follow each other, joined.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Changes {
    /// The number of the first change. It is the last number of the reader and 1. If not, the reader missed
    /// something and needs the state.
    pub first: u64,
    /// The number of the last change.
    pub last: u64,
    /// What to do, in this order.
    pub ops: Vec<Edit>,
}

impl Changes {
    /// The changes from the version `first` to `last`.
    #[must_use]
    pub fn new(first: u64, last: u64, ops: Vec<Edit>) -> Self {
        Self { first, last, ops }
    }
}

/// What a reader needs.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Since {
    /// The reader has everything.
    Nothing,
    /// The reader needs these changes. Ask again after them: one [`Changes`] has a limited length.
    Changes(Changes),
    /// The changes since then are not known. The reader needs [`Answer::state`].
    Everything,
}

/// A change without its text, which is in the block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Part { part: usize, phase: Phase },
    Open { block: u64 },
    Text { block: u64, from: usize, to: usize },
    Close { block: u64 },
    Withdraw { block: u64, reason: Reason },
}

#[derive(Clone, Debug)]
struct Step {
    change: u64,
    size: usize,
    entry: Entry,
}

/// All changes since a number.
#[derive(Clone, Debug)]
pub(super) struct Log {
    steps: Vec<Step>,
    /// The number of the last change before the first step.
    before: u64,
    last: u64,
    limit: usize,
    /// How much still fits into the last change. Nothing fits when a new one must start.
    room: usize,
}

impl Log {
    pub(super) fn new(last: u64) -> Self {
        Self {
            steps: Vec::new(),
            before: last,
            last,
            limit: LIMIT - FRAME,
            room: 0,
        }
    }

    pub(super) fn set_limit(&mut self, characters: usize) {
        self.limit = characters.max(LOWEST) - FRAME;
        self.room = 0;
    }

    pub(super) fn limit(&self) -> usize {
        self.limit
    }

    pub(super) fn last(&self) -> u64 {
        self.last
    }

    /// The next entry starts a new change.
    pub(super) fn start(&mut self) {
        self.room = 0;
    }

    /// Adds an entry. `size` is what it needs in JSON beside its frame.
    pub(super) fn add(&mut self, entry: Entry, size: usize) {
        let size = size + FRAME;
        if self.room < size {
            self.last += 1;
            self.room = self.limit;
        }
        self.room = self.room.saturating_sub(size);
        self.steps.push(Step {
            change: self.last,
            size,
            entry,
        });
    }

    /// Adds text that starts at the byte `from` of its block. A long text needs more than one change.
    pub(super) fn add_text(&mut self, block: u64, mut from: usize, mut text: &str) {
        while !text.is_empty() {
            let (mut bytes, mut size) = size::fits(text, self.room.saturating_sub(FRAME));
            if bytes < text.len() {
                // It does not fit, so it gets the space of a new change.
                self.room = 0;
                (bytes, size) = size::fits(text, self.limit - FRAME);
            }
            self.add(
                Entry::Text {
                    block,
                    from,
                    to: from + bytes,
                },
                size,
            );
            from += bytes;
            text = text.get(bytes..).unwrap_or_default();
        }
    }

    /// Goes to the state of another process. The entries of `other` are the way there. They are one change, because the
    /// other process can have other states behind the numbers between. When they do not fit into one, the way is
    /// forgotten, and readers get the state.
    pub(super) fn jump(&mut self, other: Self, last: u64) {
        if other.last > 1 || self.last + other.last > last {
            *self = Self {
                limit: self.limit,
                ..Self::new(last)
            };
            return;
        }
        self.steps.extend(other.steps.into_iter().map(|mut step| {
            step.change = last;
            step
        }));
        self.last = last;
        self.room = 0;
    }

    /// Whether the state at this number is known here. A reader of another process can have a number that this one jumped over.
    fn knows(&self, seen: u64) -> bool {
        let place = self.steps.partition_point(|step| step.change < seen);
        let step = self.steps.get(place);
        seen == self.before || step.is_some_and(|step| step.change == seen)
    }

    /// The entries after a change, as many as fit into one [`Changes`], and the number of the last one.
    fn after(&self, seen: u64) -> (&[Step], u64) {
        let steps = self
            .steps
            .get(self.steps.partition_point(|step| step.change <= seen)..)
            .unwrap_or_default();
        let mut size = 0;
        let mut end = 0;
        for change in steps.chunk_by(|one, other| one.change == other.change) {
            size += change.iter().map(|step| step.size).sum::<usize>();
            if end > 0 && size > self.limit {
                let steps = steps.get(..end).unwrap_or_default();
                return (steps, steps.last().map_or(self.last, |step| step.change));
            }
            end += change.len();
        }
        (steps, self.last)
    }
}

impl Answer {
    /// Gives a reader what it does not have. `seen` is the number of the last change that it has.
    ///
    /// Changes that follow each other become one: a slow reader gets the text of a block in one piece.
    #[must_use]
    pub fn changes_since(&self, seen: u64) -> Since {
        if seen == self.log.last {
            return Since::Nothing;
        }
        if !self.log.knows(seen) {
            return Since::Everything;
        }
        let (steps, last) = self.log.after(seen);
        let mut ops = Vec::new();
        let mut opened = None;
        for step in steps {
            self.tell(&step.entry, &mut opened, &mut ops);
        }
        Since::Changes(Changes {
            first: seen + 1,
            last,
            ops,
        })
    }

    /// Adds one entry. `opened` is the first block that opens in these changes.
    fn tell(&self, entry: &Entry, opened: &mut Option<u64>, ops: &mut Vec<Edit>) {
        match *entry {
            Entry::Part { part, phase } => {
                // The reader needs only the last phase of a part.
                let known = ops.iter_mut().rev().find_map(|op| match op {
                    Edit::Part {
                        part: number,
                        phase,
                    } if *number == part => Some(phase),
                    _ => None,
                });
                match known {
                    Some(known) => *known = phase,
                    None => ops.push(Edit::Part { part, phase }),
                }
            }
            Entry::Withdraw { block, reason } => {
                // A reader does not need to know about blocks that it never had.
                if opened.is_none_or(|first| block < first) {
                    ops.push(Edit::Withdraw { block, reason });
                }
            }
            Entry::Open { block: number } => {
                let first = *opened.get_or_insert(number);
                *opened = Some(first.min(number));
                let Some(at) = self.at(number) else { return };
                let (part, name) = (at.part, at.block.name.clone());
                ops.push(Edit::Open {
                    block: number,
                    part,
                    kind: at.block.kind,
                    name,
                });
            }
            Entry::Text {
                block: number,
                from,
                to,
            } => {
                let Some(text) = self
                    .block(number)
                    .and_then(|block| block.text.get(from..to))
                else {
                    return;
                };
                match ops.last_mut() {
                    Some(Edit::Text {
                        block,
                        text: before,
                    }) if *block == number => before.push_str(text),
                    _ => ops.push(Edit::Text {
                        block: number,
                        text: text.to_owned(),
                    }),
                }
            }
            Entry::Close { block: number } => {
                let Some(block) = self.block(number) else {
                    return;
                };
                let Some(end) = block.end else { return };
                ops.push(Edit::Close {
                    block: number,
                    end,
                    defines: block.defines.clone(),
                    valid: block.valid,
                });
            }
        }
    }
}

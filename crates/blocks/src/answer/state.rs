//! The whole answer: for a new reader, and for a store.

use serde::{Deserialize, Serialize};

use super::changes::Log;
use super::size::{self, FRAME};
use super::{Answer, Block, Phase, Placed};
use crate::HIGHEST;

/// One text of the model with its blocks.
///
/// In JSON it has `"kind": "text"`, so a program can put its own entries, for example the steps of tools, into the
/// same list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename = "text")]
#[non_exhaustive]
pub struct Part {
    /// The number of the part.
    pub part: usize,
    /// What the text is for.
    pub phase: Phase,
    /// The blocks in their order.
    pub blocks: Vec<Block>,
}

/// All that a new reader needs, or one piece of it.
///
/// A long answer has more than one piece. A part or a block can go on in the next piece: it has the same number
/// there, and the text continues.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct State {
    /// The number of the last change in this state.
    pub last: u64,
    /// The place of this piece, from 0.
    pub piece: usize,
    /// The number of pieces.
    pub pieces: usize,
    /// The parts in their order.
    pub parts: Vec<Part>,
}

/// The form for a store.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Stored {
    last: u64,
    next: u64,
    parts: Vec<Part>,
}

impl From<Answer> for Stored {
    fn from(answer: Answer) -> Self {
        let last = answer.last();
        let mut parts: Vec<Part> = Vec::with_capacity(answer.parts.len());
        for (part, phase) in answer.parts.into_iter().enumerate() {
            parts.push(Part {
                part,
                phase,
                blocks: Vec::new(),
            });
        }
        for placed in answer.blocks {
            if let Some(part) = parts.get_mut(placed.part) {
                part.blocks.push(placed.block);
            }
        }
        Self {
            last,
            next: answer.next,
            parts,
        }
    }
}

impl TryFrom<Stored> for Answer {
    type Error = &'static str;

    fn try_from(stored: Stored) -> Result<Self, Self::Error> {
        let blocks = stored.parts.iter().flat_map(|part| &part.blocks);
        let numbers: Vec<u64> = blocks.map(|block| block.block).collect();
        let highest = [
            stored.last,
            stored.next,
            numbers.last().copied().unwrap_or_default(),
        ];
        if !numbers.is_sorted_by(|one, next| one < next) || highest.iter().any(|it| *it > HIGHEST) {
            return Err("the stored state of an answer is damaged");
        }
        let mut answer = Self {
            log: Log::new(stored.last),
            ..Self::new()
        };
        for (part, stored) in stored.parts.into_iter().enumerate() {
            answer.parts.push(stored.phase);
            answer.blocks.extend(
                stored
                    .blocks
                    .into_iter()
                    .map(|block| Placed { part, block }),
            );
        }
        let used = answer
            .blocks
            .last()
            .map_or(0, |placed| placed.block.block + 1);
        answer.next = stored.next.max(used);
        Ok(answer)
    }
}

impl Answer {
    /// Gives everything that readers may see, in one or more pieces.
    #[must_use]
    pub fn state(&self) -> Vec<State> {
        let mut pieces = Pieces {
            limit: self.log.limit(),
            room: 0,
            all: Vec::new(),
        };
        pieces.start();
        let mut blocks = self.blocks.iter().peekable();
        for (part, phase) in self.parts.iter().copied().enumerate() {
            pieces.part(part, phase);
            while let Some(placed) = blocks.next_if(|placed| placed.part == part) {
                pieces.block(part, phase, &placed.block);
            }
        }
        let count = pieces.all.len();
        let last = self.last();
        let state = |(piece, parts)| State {
            last,
            piece,
            pieces: count,
            parts,
        };
        pieces.all.into_iter().enumerate().map(state).collect()
    }
}

/// Fills one piece after the other.
struct Pieces {
    limit: usize,
    room: usize,
    all: Vec<Vec<Part>>,
}

impl Pieces {
    fn start(&mut self) {
        self.all.push(Vec::new());
        self.room = self.limit;
    }

    fn part(&mut self, part: usize, phase: Phase) {
        if self.room < FRAME {
            self.start();
        }
        self.room = self.room.saturating_sub(FRAME);
        if let Some(parts) = self.all.last_mut() {
            parts.push(Part {
                part,
                phase,
                blocks: Vec::new(),
            });
        }
    }

    fn block(&mut self, part: usize, phase: Phase, block: &Block) {
        let names = block
            .name
            .iter()
            .chain(&block.defines)
            .map(|name| size::json(name) + 3)
            .sum::<usize>();
        let mut text = if block.is_readable() {
            block.text.as_str()
        } else {
            ""
        };
        loop {
            // A block that does not fit starts in a new piece, and fills more of them when it must.
            let frame = FRAME + names;
            let (mut bytes, mut size) = size::fits(text, self.room.saturating_sub(frame));
            if self.room < frame || bytes < text.len() {
                self.start();
                self.part(part, phase);
                (bytes, size) = size::fits(text, self.room.saturating_sub(frame));
            }
            let (now, rest) = text.split_at(bytes);
            self.room = self.room.saturating_sub(frame + size);
            let mut piece = Block {
                text: now.to_owned(),
                ..Block::new(block.block, block.kind, block.name.clone())
            };
            if rest.is_empty() {
                piece.end = block.end;
                piece.valid = block.valid;
                piece.defines.clone_from(&block.defines);
            }
            if let Some(part) = self.all.last_mut().and_then(|parts| parts.last_mut()) {
                part.blocks.push(piece);
            }
            if rest.is_empty() {
                return;
            }
            text = rest;
        }
    }
}

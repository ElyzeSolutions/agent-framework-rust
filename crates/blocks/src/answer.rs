//! The state of an answer, and the difference for each reader.

use serde::{Deserialize, Serialize};

use crate::{Cutter, End, Kind, Op, Rules};

mod changes;
mod rewrite;
mod size;
mod state;

pub use changes::{Changes, Edit, Reason, Since};
pub use rewrite::Rewrite;
pub use state::{Part, State};

use changes::{Entry, Log};

/// What a text of an answer is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Phase {
    /// The answer to the question.
    Answer,
    /// What the model says about its work, for example before it calls a tool.
    Comment,
}

/// One block with its text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Block {
    /// The number of the block in the answer.
    pub block: u64,
    /// What the block is.
    pub kind: Kind,
    /// The language of the code, or the registered name of a [`Kind::Whole`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The Markdown of the block, with the blank lines before it.
    pub text: String,
    /// How the block ended. It is missing as long as the block is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<End>,
    /// The labels that a [`Kind::Definition`] gives a target to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defines: Vec<String>,
    /// Whether a [`Kind::Whole`] can be used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid: Option<bool>,
}

impl Block {
    fn new(block: u64, kind: Kind, name: Option<String>) -> Self {
        Self {
            block,
            kind,
            name,
            text: String::new(),
            end: None,
            defines: Vec::new(),
            valid: None,
        }
    }

    /// Whether readers may see the text. The text of a registered fence is for them only when it is complete and
    /// can be used.
    fn is_readable(&self) -> bool {
        self.kind != Kind::Whole || (self.end.is_some() && self.valid != Some(false))
    }
}

/// Cuts a complete text into blocks, for example a stored answer. A live answer has the same blocks.
#[must_use]
pub fn blocks(text: &str, rules: Rules) -> Vec<Block> {
    let mut answer = Answer::new();
    let mut cutter = Cutter::new(rules);
    answer.apply(cutter.push(text));
    answer.apply(cutter.finish(End::Complete));
    answer
        .blocks
        .into_iter()
        .map(|placed| placed.block)
        .collect()
}

/// All blocks of an answer, in the parts of the text that the model wrote.
///
/// Each change gets a number: 1, 2, 3. A reader remembers the last number that it has, and
/// [`Answer::changes_since`] gives the rest in one step. A reader that is new gets [`Answer::state`].
///
/// The form for a store is the JSON of this type. It keeps all text, also the text of a registered fence that
/// cannot be used. Readers never get that text. A damaged form is an error.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "state::Stored", into = "state::Stored")]
pub struct Answer {
    blocks: Vec<Placed>,
    /// The phase of each part. The number of a part is its place here.
    parts: Vec<Phase>,
    next: u64,
    log: Log,
}

/// A block and its part.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Placed {
    part: usize,
    block: Block,
}

impl Default for Answer {
    fn default() -> Self {
        Self::new()
    }
}

impl Answer {
    /// Makes an answer without text.
    #[must_use]
    pub fn new() -> Self {
        Self {
            blocks: Vec::new(),
            parts: Vec::new(),
            next: 0,
            log: Log::new(0),
        }
    }

    /// Sets how many characters the JSON of one [`Changes`] or [`State`] may have. The start value is 60,000.
    ///
    /// The number counts as JavaScript does, in UTF-16 units. Set it before the first change: it is not a part of
    /// the stored form. A value below 8,000 counts as 8,000, because a name or a label is never cut.
    #[must_use]
    pub fn with_limit(mut self, characters: usize) -> Self {
        self.log.set_limit(characters);
        self
    }

    /// The number of the last change.
    #[must_use]
    pub fn last(&self) -> u64 {
        self.log.last()
    }

    /// The number that the next block must have at least. It never goes back, also not after
    /// [`Self::withdraw`].
    #[must_use]
    pub fn next_block(&self) -> u64 {
        self.next
    }

    /// The blocks in their order, with all their text.
    pub fn blocks(&self) -> impl Iterator<Item = &Block> {
        self.blocks.iter().map(|placed| &placed.block)
    }

    /// Starts a new text and gives the number of this part. All blocks after this belong to it.
    pub fn start_part(&mut self, phase: Phase) -> usize {
        let part = self.parts.len();
        self.parts.push(phase);
        self.log.start();
        self.log.add(Entry::Part { part, phase }, 0);
        part
    }

    /// Moves a part to another phase. For example, text without a mark becomes a comment when a tool call follows.
    pub fn set_phase(&mut self, part: usize, phase: Phase) {
        if let Some(old) = self.parts.get_mut(part).filter(|old| **old != phase) {
            *old = phase;
            self.log.start();
            self.log.add(Entry::Part { part, phase }, 0);
        }
    }

    /// Takes what a [`crate::Pace`] or a [`Cutter`] gave. All of it is one change, if it is not too long for one.
    ///
    /// Without a part, this starts one with [`Phase::Answer`]. An operation for a block that is closed or withdrawn
    /// does nothing.
    pub fn apply(&mut self, ops: impl IntoIterator<Item = Op>) {
        self.log.start();
        for op in ops {
            self.step(op);
        }
    }

    /// Takes a block and all blocks after it away. The numbers are not used again.
    pub fn withdraw(&mut self, block: u64, reason: Reason) {
        self.log.start();
        self.remove(block, reason);
    }

    fn remove(&mut self, block: u64, reason: Reason) {
        let keep = self
            .blocks
            .partition_point(|placed| placed.block.block < block);
        if keep < self.blocks.len() {
            self.blocks.truncate(keep);
            self.log.add(Entry::Withdraw { block, reason }, 0);
        }
    }

    fn step(&mut self, op: Op) {
        match op {
            Op::Open { block, kind, name } if block >= self.next => {
                if self.parts.is_empty() {
                    self.parts.push(Phase::Answer);
                    self.log.add(
                        Entry::Part {
                            part: 0,
                            phase: Phase::Answer,
                        },
                        0,
                    );
                }
                self.next = block + 1;
                let size = name.as_deref().map_or(0, size::json);
                let part = self.parts.len() - 1;
                self.blocks.push(Placed {
                    part,
                    block: Block::new(block, kind, name),
                });
                self.log.add(Entry::Open { block }, size);
            }
            Op::Text { block, text } => {
                let Some(open) = open_block(&mut self.blocks, block) else {
                    return;
                };
                let from = open.text.len();
                open.text.push_str(&text);
                if open.kind != Kind::Whole {
                    self.log.add_text(block, from, &text);
                }
            }
            Op::Close {
                block,
                end,
                defines,
                valid,
            } => {
                let Some(open) = open_block(&mut self.blocks, block) else {
                    return;
                };
                open.end = Some(end);
                // Nobody can use a part of a registered fence.
                let half = open.kind == Kind::Whole && end != End::Complete;
                open.valid = if half { Some(false) } else { valid };
                let size = defines.iter().map(|label| size::json(label) + 3).sum();
                open.defines = defines;
                if open.kind == Kind::Whole && open.is_readable() {
                    self.log.add_text(block, 0, &open.text);
                }
                self.log.add(Entry::Close { block }, size);
            }
            Op::Open { .. } => {}
        }
    }

    fn block(&self, number: u64) -> Option<&Block> {
        self.at(number).map(|placed| &placed.block)
    }

    fn at(&self, number: u64) -> Option<&Placed> {
        let at = self
            .blocks
            .binary_search_by_key(&number, |placed| placed.block.block)
            .ok()?;
        self.blocks.get(at)
    }
}

/// The block, if it is open. Only the last block can be open.
fn open_block(blocks: &mut [Placed], block: u64) -> Option<&mut Block> {
    let last = &mut blocks.last_mut()?.block;
    (last.block == block && last.end.is_none()).then_some(last)
}

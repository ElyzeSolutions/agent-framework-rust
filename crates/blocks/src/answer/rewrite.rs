//! When another text of the same answer is right: the final text of the model, or the state of another process.

use super::changes::{Entry, Log};
use super::{Answer, Block, Reason, blocks, size};
use crate::{Op, Rules};

/// The way from the blocks of a part to its final text.
///
/// The program can check the new blocks in `ops` before it gives this to [`Answer::settle`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Rewrite {
    /// This block and all blocks after it go away.
    pub withdraw: Option<u64>,
    /// What comes after that.
    pub ops: Vec<Op>,
}

impl Answer {
    /// Compares the last part with its final text. It gives nothing when they are equal.
    ///
    /// Call it after the last text of the part. When the last block is still open and the final text only goes on, the
    /// block stays and gets the rest.
    #[must_use]
    pub fn compare(&self, text: &str, rules: Rules) -> Option<Rewrite> {
        let part = self.parts.len().checked_sub(1);
        let start = self
            .blocks
            .partition_point(|placed| Some(placed.part) < part);
        let mut old = self
            .blocks
            .iter()
            .skip(start)
            .map(|placed| &placed.block)
            .peekable();
        let mut new = blocks(text, rules).into_iter().peekable();
        while let Some(block) = old.peek()
            && new
                .next_if(|new| block.end.is_some() && is_same(block, new))
                .is_some()
        {
            old.next();
        }
        let mut ops = Vec::new();
        let mut withdraw = None;
        if let Some(block) = old.next() {
            let grows = |new: &Block| {
                block.end.is_none()
                    && (block.kind, &block.name) == (new.kind, &new.name)
                    && new.text.starts_with(&block.text)
            };
            match new.next_if(grows) {
                Some(new) => {
                    let rest = new
                        .text
                        .get(block.text.len()..)
                        .unwrap_or_default()
                        .to_owned();
                    ops.extend(finish(block.block, rest, new));
                }
                None => withdraw = Some(block.block),
            }
        }
        for (number, block) in (self.next..).zip(new) {
            ops.push(Op::Open {
                block: number,
                kind: block.kind,
                name: block.name.clone(),
            });
            let text = block.text.clone();
            ops.extend(finish(number, text, block));
        }
        (withdraw.is_some() || !ops.is_empty()).then_some(Rewrite { withdraw, ops })
    }

    /// Takes the result of [`Self::compare`], as one change.
    pub fn settle(&mut self, rewrite: Rewrite) {
        self.log.start();
        if let Some(block) = rewrite.withdraw {
            self.remove(block, Reason::Rewritten);
        }
        for op in rewrite.ops {
            self.step(op);
        }
    }

    /// Goes to a newer state of the same answer, for example one that another process stored.
    ///
    /// The readers of this process get only the difference, with the numbers of the other process. An older state
    /// does nothing.
    pub fn follow(&mut self, newer: Self) {
        if newer.last() <= self.last() {
            return;
        }
        let mut way = Log::new(0);
        way.set_limit(self.log.limit() + size::FRAME);
        self.way_to(&newer, &mut way);
        self.log.jump(way, newer.last());
        self.blocks = newer.blocks;
        self.parts = newer.parts;
        self.next = newer.next;
    }

    fn way_to(&self, newer: &Self, way: &mut Log) {
        let kept = |block: &Block| {
            newer
                .block(block.block)
                .is_some_and(|new| new.text.starts_with(&block.text))
        };
        let gone = self
            .blocks()
            .find(|block| !kept(block))
            .map(|block| block.block);
        if let Some(block) = gone {
            way.add(
                Entry::Withdraw {
                    block,
                    reason: Reason::Rewritten,
                },
                0,
            );
        }
        let mut blocks = newer.blocks.iter().peekable();
        for (part, phase) in newer.parts.iter().copied().enumerate() {
            if self.parts.get(part) != Some(&phase) {
                way.add(Entry::Part { part, phase }, 0);
            }
            while let Some(placed) = blocks.next_if(|placed| placed.part == part) {
                let block = &placed.block;
                let old = self
                    .block(block.block)
                    .filter(|old| gone.is_none_or(|gone| old.block < gone));
                if old.is_none() {
                    way.add(
                        Entry::Open { block: block.block },
                        block.name.as_deref().map_or(0, size::json),
                    );
                }
                let from = old
                    .filter(|old| old.is_readable())
                    .map_or(0, |old| old.text.len());
                if block.is_readable() {
                    way.add_text(
                        block.block,
                        from,
                        block.text.get(from..).unwrap_or_default(),
                    );
                }
                if block.end.is_some() && old.is_none_or(|old| old.end.is_none()) {
                    way.add(
                        Entry::Close { block: block.block },
                        block.defines.iter().map(|it| size::json(it) + 3).sum(),
                    );
                }
            }
        }
    }
}

fn is_same(old: &Block, new: &Block) -> bool {
    (old.kind, &old.name, &old.text) == (new.kind, &new.name, &new.text)
}

/// The text and the end of a block.
fn finish(number: u64, text: String, block: Block) -> impl Iterator<Item = Op> {
    let text = (!text.is_empty()).then_some(Op::Text {
        block: number,
        text,
    });
    let close = block.end.map(|end| Op::Close {
        block: number,
        end,
        defines: block.defines,
        valid: block.valid,
    });
    text.into_iter().chain(close)
}

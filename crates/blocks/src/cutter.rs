//! Text in, blocks out.

use serde::{Deserialize, Serialize};

mod block;
mod fence;
mod front;
mod line;
mod list;
mod safe;
mod table;

use self::block::{Content, Reading, Scene, Start};
use self::front::Front;
use self::safe::Safe;
use crate::{End, Kind, Op, Rules};

/// Cuts Markdown that arrives in parts into blocks.
///
/// It has no clock: [`crate::Pace`] decides when an open paragraph has waited long enough. Its state can be saved
/// after each call and go on in another process.
///
/// ```
/// use agent_framework_blocks::{Cutter, End, Kind, Op, Rules};
///
/// let mut cutter = Cutter::new(Rules::new());
/// let ops = cutter.push("- one\n- tw");
/// assert_eq!(
///     ops,
///     [
///         Op::Open { block: 0, kind: Kind::List, name: None },
///         Op::Text { block: 0, text: "- one\n".to_owned() },
///     ]
/// );
/// let ops = cutter.finish(End::Complete);
/// assert_eq!(ops[0], Op::Text { block: 0, text: "- tw".to_owned() });
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cutter {
    rules: Rules,
    /// The number of the next block.
    next: u64,
    scene: Scene,
    open: Option<Open>,
    /// Text of the open block that is not out. It has only complete lines.
    held: String,
    /// The length of the last line in `held`, or 0 when it has only blank lines.
    last: usize,
    /// The last line in `held` can be the head of a table. Its text starts here.
    head: Option<usize>,
    /// Blank lines that wait for the block of the next line.
    blanks: String,
    line: Line,
    safe: Safe,
    /// The place where the line starts, in bytes from the start of the text.
    line_from: usize,
}

/// The open block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Open {
    /// Missing as long as nothing of the block is out.
    block: Option<u64>,
    kind: Kind,
    name: Option<String>,
    defines: Vec<String>,
}

/// The line that is not complete.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Line {
    text: String,
    /// The bytes that are out.
    out: usize,
    front: Front,
    /// The blocks know already where this line belongs.
    placed: bool,
    search: Search,
}

/// How far the search for safe places is in the line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Search {
    #[default]
    NotStarted,
    /// The line has no text that can be cut.
    Nothing,
    /// The next byte to read.
    At(usize),
    /// This line can be the head of a table. The next line decides if its text can be cut.
    Later(usize),
}

impl Cutter {
    /// Makes a cutter that starts with block 0.
    #[must_use]
    pub fn new(rules: Rules) -> Self {
        Self::starting_at(rules, 0)
    }

    /// Makes a cutter for a later text of the same answer. [`crate::Answer::next_block`] knows the number.
    #[must_use]
    pub fn starting_at(rules: Rules, block: u64) -> Self {
        Self {
            rules,
            next: block,
            scene: Scene::default(),
            open: None,
            held: String::new(),
            last: 0,
            head: None,
            blanks: String::new(),
            line: Line::default(),
            safe: Safe::default(),
            line_from: 0,
        }
    }

    /// The number that the next block gets.
    #[must_use]
    pub fn next_block(&self) -> u64 {
        self.next
    }

    /// Whether some text did not go out yet. Blank lines do not count.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        !self.held.is_empty()
            || (!self.line.front.is_blank() && self.line.out < self.line.text.len())
    }

    /// Takes new text. Gives only complete pieces: a paragraph, an item, a row, a line of code.
    pub fn push(&mut self, text: &str) -> Vec<Op> {
        let mut ops = Vec::new();
        for part in text.split_inclusive('\n') {
            self.line.text.push_str(part);
            if part.ends_with('\n') {
                self.end_line(End::Complete, &mut ops);
                continue;
            }
            self.line.front.feed(part);
            if self.line.front.starts() && self.is_certain() && !self.line.placed {
                let reading = self.scene.read(&self.line.text, &self.rules);
                self.place(&reading, &mut ops);
            }
        }
        ops
    }

    /// Gives the part of the open text that can already be shown: up to the end of a sentence, or else of a word.
    ///
    /// It never gives a part of a row, of a line of code, of a heading or of a registered fence. It gives nothing
    /// when there is no safe place.
    pub fn flush(&mut self) -> Vec<Op> {
        let mut ops = Vec::new();
        if self.scene.is_fence() {
            return ops;
        }
        if self.line.front.is_text() && self.is_certain() {
            if self.line.search == Search::NotStarted {
                let reading = self.scene.read(&self.line.text, &self.rules);
                self.place(&reading, &mut ops);
                self.search(&reading);
            }
            self.read_line();
        }
        let cuts = self
            .open
            .as_ref()
            .is_some_and(|open| matches!(open.kind, Kind::Paragraph | Kind::List | Kind::Quote));
        let from =
            (self.line_from + self.line.out).saturating_sub(self.held.len() + self.blanks.len());
        if cuts && let Some(cut) = self.safe.cut(from) {
            self.release_to(from, cut, &mut ops);
        }
        ops
    }

    /// Ends the text and gives all that is left. After this, the cutter can take the next text of the answer.
    pub fn finish(&mut self, end: End) -> Vec<Op> {
        let mut ops = Vec::new();
        if !self.line.text.is_empty() {
            self.end_line(end, &mut ops);
        }
        if let Some(kind) = self.open.as_ref().map(|open| open.kind) {
            self.release(self.held.len(), &mut ops);
            // Its fence was never closed, so nobody can use it, also when the model ended normally.
            self.close(
                if kind == Kind::Whole {
                    End::Interrupted
                } else {
                    end
                },
                &mut ops,
            );
        }
        *self = Self::starting_at(std::mem::take(&mut self.rules), self.next);
        ops
    }

    /// Whether no later character can change what the line is. A line below the head of a table can be the
    /// separator.
    fn is_certain(&self) -> bool {
        !(self.scene.has_head() && self.line.front.can_separate())
    }

    /// The line is complete, or the text ends here. `end` is for a block that ends with this line.
    fn end_line(&mut self, end: End, ops: &mut Vec<Op>) {
        if line::is_blank(&self.line.text) {
            self.blank_line(ops);
        } else {
            let reading = self.scene.read(&self.line.text, &self.rules);
            self.place(&reading, ops);
            self.search(&reading);
            self.read_line();
            self.keep_line(reading, end, ops);
        }
        self.line_from += self.line.text.len();
        self.line = Line::default();
    }

    fn blank_line(&mut self, ops: &mut Vec<Op>) {
        let kind = self.open.as_ref().map(|open| open.kind);
        let ends = matches!(kind, Some(Kind::Paragraph | Kind::Table | Kind::Quote));
        // The lines of a registered fence go out together.
        if ends || !self.scene.holds() {
            self.release(self.held.len(), ops);
        }
        if ends {
            self.close(End::Complete, ops);
        }
        self.scene.blank();
        self.head = None;
        self.blanks.push_str(&self.line.text);
    }

    /// Finds the block of the line, and gives the text before the line that is complete now.
    fn place(&mut self, reading: &Reading, ops: &mut Vec<Op>) {
        if self.line.placed {
            return;
        }
        self.line.placed = true;
        match &reading.start {
            Start::Same => {
                let kind = self.open.as_ref().map(|open| open.kind);
                let fence = reading.content == Content::FenceOpens && reading.scene.holds();
                let ends = match kind {
                    Some(Kind::List) => reading.item || fence,
                    Some(Kind::Quote) => reading.content == Content::Nothing && !self.scene.holds(),
                    _ => false,
                };
                if ends {
                    self.release(self.held.len(), ops);
                }
                self.held.push_str(&self.blanks);
                self.blanks.clear();
            }
            Start::Table => self.start_table(ops),
            Start::New {
                kind,
                name,
                defines,
            } => {
                self.release(self.held.len(), ops);
                self.close(End::Complete, ops);
                self.held.push_str(&self.blanks);
                self.blanks.clear();
                self.safe = Safe::default();
                let open = Open {
                    block: None,
                    kind: *kind,
                    name: name.clone(),
                    defines: defines.clone(),
                };
                self.open = Some(open);
                if *kind == Kind::Whole {
                    self.number(ops);
                }
            }
        }
    }

    /// The last line was the head of a table. The text before it stays a paragraph.
    fn start_table(&mut self, ops: &mut Vec<Op>) {
        let before = self.held.len().saturating_sub(self.last);
        let alone = self.held.get(..before).is_some_and(line::is_blank);
        if !alone || self.open.as_ref().is_some_and(|open| open.block.is_some()) {
            self.release(before, ops);
            self.close(End::Complete, ops);
        }
        self.open = Some(Open {
            block: None,
            kind: Kind::Table,
            name: None,
            defines: Vec::new(),
        });
    }

    /// Starts the search for safe places in the line.
    fn search(&mut self, reading: &Reading) {
        if self.line.search != Search::NotStarted {
            return;
        }
        let head = self.head.take();
        if reading.start == Start::Same {
            if !matches!(reading.content, Content::Text { fresh: false, .. }) {
                // The text before this line is complete, but a registered fence goes out in one piece.
                if self.last > 0 && !self.scene.holds() {
                    self.safe.mark(self.line_from);
                }
            } else if let Some(at) = head {
                // It was not the head of a table.
                let row = self
                    .held
                    .get(self.held.len().saturating_sub(self.last)..)
                    .unwrap_or_default();
                self.safe.feed(
                    self.line_from - self.last + at,
                    row.get(at..).unwrap_or_default(),
                );
            }
        }
        self.line.search = match reading.content {
            Content::Text { at, fresh, pipe } => {
                if fresh {
                    self.safe.restart(self.line_from + at);
                }
                if pipe {
                    Search::Later(at)
                } else {
                    Search::At(at)
                }
            }
            _ => Search::Nothing,
        };
    }

    /// Reads the new text of the line for safe places.
    fn read_line(&mut self) {
        if let Search::At(at) = self.line.search {
            self.safe.feed(
                self.line_from + at,
                self.line.text.get(at..).unwrap_or_default(),
            );
            self.line.search = Search::At(self.line.text.len());
        }
    }

    /// Adds the complete line to its block.
    fn keep_line(&mut self, reading: Reading, end: End, ops: &mut Vec<Op>) {
        self.held
            .push_str(self.line.text.get(self.line.out..).unwrap_or_default());
        self.last = self.line.text.len();
        if let Search::Later(at) = self.line.search {
            self.head = Some(at);
        }
        let holds = self.scene.holds() || reading.scene.holds();
        self.scene = reading.scene;
        let closed = reading.content == Content::FenceCloses;
        let fence = closed || matches!(reading.content, Content::FenceOpens | Content::FenceInside);
        let kind = self.open.as_ref().map(|open| open.kind);
        match kind {
            Some(Kind::Heading | Kind::Rule | Kind::Definition) => {
                self.release(self.held.len(), ops);
                self.close(end, ops);
            }
            Some(Kind::Table | Kind::Code) => self.release(self.held.len(), ops),
            Some(Kind::Whole) if closed => self.release(self.held.len(), ops),
            Some(Kind::List) if fence && (closed || !holds) => self.release(self.held.len(), ops),
            _ => {}
        }
        if closed && matches!(kind, Some(Kind::Code | Kind::Whole)) {
            self.close(End::Complete, ops);
        }
        if reading.content == Content::Line || closed || (fence && !holds) {
            self.safe.mark(self.line_from + self.line.text.len());
        }
    }

    /// Gives the first text of `held`.
    fn release(&mut self, bytes: usize, ops: &mut Vec<Op>) {
        if bytes == 0 {
            return;
        }
        let text = if bytes >= self.held.len() {
            self.last = 0;
            std::mem::take(&mut self.held)
        } else {
            self.held.drain(..bytes).collect()
        };
        self.give(text, ops);
    }

    /// Gives all text from the place `from`, which is the first that is not out, to the place `cut`.
    fn release_to(&mut self, from: usize, cut: usize, ops: &mut Vec<Op>) {
        self.release((cut - from).min(self.held.len()), ops);
        if let Some(out) = cut
            .checked_sub(self.line_from)
            .filter(|out| *out > self.line.out)
        {
            let text = self
                .line
                .text
                .get(self.line.out..out)
                .unwrap_or_default()
                .to_owned();
            self.line.out = out;
            self.give(text, ops);
        }
    }

    fn give(&mut self, text: String, ops: &mut Vec<Op>) {
        let Some(block) = self.number(ops) else {
            return;
        };
        match ops.last_mut() {
            Some(Op::Text {
                block: last,
                text: before,
            }) if *last == block => before.push_str(&text),
            _ => ops.push(Op::Text { block, text }),
        }
    }

    /// The number of the open block. The first call opens the block for the reader.
    fn number(&mut self, ops: &mut Vec<Op>) -> Option<u64> {
        let open = self.open.as_mut()?;
        if let Some(block) = open.block {
            return Some(block);
        }
        let block = self.next;
        self.next += 1;
        open.block = Some(block);
        ops.push(Op::Open {
            block,
            kind: open.kind,
            name: open.name.clone(),
        });
        Some(block)
    }

    fn close(&mut self, end: End, ops: &mut Vec<Op>) {
        let Some(open) = self.open.take() else { return };
        let Some(block) = open.block else { return };
        let valid = (open.kind == Kind::Whole && end != End::Complete).then_some(false);
        ops.push(Op::Close {
            block,
            end,
            defines: open.defines,
            valid,
        });
    }
}

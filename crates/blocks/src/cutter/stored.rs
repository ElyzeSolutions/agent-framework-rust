//! Reads the state of a cutter from a store, and refuses a damaged one: its places can be outside of the text or inside of a letter.

use serde::de::Error;
use serde::{Deserialize, Deserializer};

use super::front::Front;
use super::{Cutter, Line, Open, Safe, Scene, Search};
use crate::{HIGHEST, Rules};

/// The fields of a [`Cutter`], before the check.
#[derive(Deserialize)]
#[serde(remote = "Cutter")]
struct Stored {
    rules: Rules,
    next: u64,
    scene: Scene,
    open: Option<Open>,
    held: String,
    last: usize,
    head: Option<usize>,
    blanks: String,
    line: Line,
    safe: Safe,
    line_from: usize,
}

impl<'de> Deserialize<'de> for Cutter {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let cutter = Stored::deserialize(deserializer)?;
        if cutter.fits() {
            Ok(cutter)
        } else {
            Err(D::Error::custom("the stored state of a cutter is damaged"))
        }
    }
}

impl Cutter {
    /// Whether all places fit to the text, and no number is too large to grow.
    fn fits(&self) -> bool {
        let (line, from) = (&self.line, self.line_from);
        let Some(rest) = line.text.get(line.out..) else {
            return false;
        };
        // All text that is not out.
        let waiting = [&*self.held, &*self.blanks, rest].concat();
        let end = from.saturating_add(line.text.len());
        let Some(start) = end.checked_sub(waiting.len()) else {
            return false;
        };
        let mut front = Front::default();
        front.feed(&line.text);
        let searched = match line.search {
            Search::At(at) | Search::Later(at) => at,
            Search::NotStarted | Search::Nothing => 0,
        };
        // The last line can be the head of a table, which starts there.
        let last = self.held.len().saturating_sub(self.last);
        self.next <= HIGHEST
            && from <= usize::MAX / 2
            && self.last <= from
            && self.head.is_none_or(|at| at <= from)
            && front == line.front
            && line.text.is_char_boundary(searched)
            && (!self.scene.has_head() || self.held.is_char_boundary(last))
            && self.safe.fits(start, end, &waiting)
    }
}

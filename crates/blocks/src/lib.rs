//! Cuts streamed Markdown into blocks, decides when they go out, and keeps the state of an answer.
//!
//! ```text
//! text of a model -> Cutter -> Pace -> your check -> Answer -> store
//!                    (rules)   (time)                  |
//!                                                      +-> the difference for each reader
//! ```
//!
//! - [`Cutter`]: text in, blocks out. It has no clock.
//! - [`Pace`]: holds the blocks until it is time to show them. The caller gives the time.
//! - [`Answer`]: all blocks of an answer. [`Answer::changes_since`] gives each reader what it does not have yet.
//!
//! Nothing here reads, writes or waits. So a program can check, change or refuse each [`Op`] between the parts.
//!
//! These things are always true:
//!
//! 1. The blocks together are the text, without the blank lines at its end.
//! 2. The parts in which the text arrives do not change the blocks, and [`Cutter::flush`] does not change them.
//! 3. So a live answer and a stored answer have the same blocks.
//! 4. The work grows with the new text, not with the length of the answer.
//! 5. Each block can be drawn alone: the drawn blocks together look like the drawn text. This is not true for
//!    raw HTML, mathematics, footnotes and link definitions, which can reach over several blocks.
//!
//! ```
//! use agent_framework_blocks::{Answer, Cutter, End, Kind, Rules};
//!
//! let mut cutter = Cutter::new(Rules::new());
//! let mut answer = Answer::new();
//! answer.apply(cutter.push("# Plan\n\nFirst we "));
//! answer.apply(cutter.push("read.\n\nThen"));
//! answer.apply(cutter.finish(End::Complete));
//!
//! let kinds: Vec<Kind> = answer.blocks().map(|block| block.kind).collect();
//! assert_eq!(kinds, [Kind::Heading, Kind::Paragraph, Kind::Paragraph]);
//! ```

mod answer;
mod cutter;
mod op;
mod pace;

pub use answer::{
    Answer, Block, Changes, Edit, Part, Phase, Reason, Rewrite, Since, State, blocks,
};
pub use cutter::Cutter;
pub use op::{End, Kind, Op, Rules};
pub use pace::{Pace, Timing};

/// The highest number of a block or a change in a stored state. A damaged state can have a higher one, which cannot grow.
const HIGHEST: u64 = u64::MAX / 2;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

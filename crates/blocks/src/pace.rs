//! Decides when blocks go out.

use std::time::{Duration, Instant};

use crate::{Cutter, End, Kind, Op};

/// The times of a [`Pace`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Timing {
    /// The shortest time between two releases. A piece that is ready before goes out when this time is over.
    pub gap: Duration,
    /// After this time without new text, the open text goes out as far as it is safe.
    pub pause: Duration,
    /// The same, for text that waits this long although new text arrives.
    pub longest: Duration,
    /// The same as `longest`, for the first text.
    pub first: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            gap: Duration::from_millis(100),
            pause: Duration::from_millis(800),
            longest: Duration::from_millis(1_500),
            first: Duration::from_millis(700),
        }
    }
}

/// Holds the pieces of a [`Cutter`] until it is time to show them.
///
/// It never looks at a clock. The caller gives the time with each call, and calls [`Pace::wake`] at
/// [`Pace::deadline`] when no text arrives before.
///
/// All that one call gives belongs together: show it in one step.
///
/// - A heading, or a line that is only bold, waits for the piece after it.
/// - The start of a registered fence goes out at once, so a reader can prepare its place.
/// - [`Pace::finish`] gives everything at once.
///
/// ```
/// use std::time::{Duration, Instant};
///
/// use agent_framework_blocks::{Cutter, Pace, Rules, Timing};
///
/// let start = Instant::now();
/// let mut pace = Pace::new(Cutter::new(Rules::new()), Timing::default());
/// assert!(pace.push("This paragraph is still ope", start).is_empty());
/// let wake = pace.deadline().unwrap();
/// assert_eq!(wake, start + Duration::from_millis(700));
/// assert_eq!(pace.wake(wake).len(), 2); // It opens, with "This paragraph is still ".
/// ```
#[derive(Clone, Debug)]
pub struct Pace {
    cutter: Cutter,
    timing: Timing,
    /// Operations that did not go out yet.
    ready: Vec<Op>,
    /// So many of them can go out. The others are titles that wait for the piece after them.
    solid: usize,
    /// The titles go out too: they waited long enough.
    forced: bool,
    /// When the last text went out.
    released: Option<Instant>,
    /// Some of this text is out already.
    started: bool,
    /// When the last text arrived. It is missing after a pause that gave its text already.
    arrived: Option<Instant>,
    /// Since when some text waits.
    waits: Option<Instant>,
    /// The time is over, but there was no safe place. Each new text tries again.
    late: bool,
}

/// True when this time is over since a moment. This way no sum can be too large for a clock.
fn is_over(since: Instant, time: Duration, now: Instant) -> bool {
    now.checked_duration_since(since)
        .is_some_and(|gone| gone >= time)
}

impl Pace {
    /// Puts times to a cutter.
    #[must_use]
    pub fn new(cutter: Cutter, timing: Timing) -> Self {
        Self {
            cutter,
            timing,
            ready: Vec::new(),
            solid: 0,
            forced: false,
            released: None,
            started: false,
            arrived: None,
            waits: None,
            late: false,
        }
    }

    /// Takes new text, and gives what can be shown now.
    pub fn push(&mut self, text: &str, now: Instant) -> Vec<Op> {
        if text.is_empty() {
            return self.wake(now);
        }
        let due = self.late || self.flush_at().is_some_and(|at| at <= now);
        let ops = self.cutter.push(text);
        let goes_on = has_text(&ops);
        self.add(ops);
        self.arrived = Some(now);
        if self.waits.is_none() && self.has_text() {
            self.waits = Some(now);
        }
        if due && !goes_on {
            self.flush();
        } else if due {
            // The text that waited too long is complete now. If it is a title, it does not wait again.
            self.late = false;
            self.forced = self.solid == 0;
        }
        self.release(now)
    }

    /// When the caller must call [`Self::wake`], if no text arrives before. Nothing waits when it is missing.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        if self.can_release() {
            self.released?.checked_add(self.timing.gap)
        } else {
            self.flush_at()
        }
    }

    /// Gives what can be shown now without new text.
    pub fn wake(&mut self, now: Instant) -> Vec<Op> {
        if self.flush_at().is_some_and(|at| at <= now) {
            self.flush();
            // One pause gives text one time. After it, only the longest wait counts for the rest.
            let pause = self.timing.pause;
            self.arrived = self.arrived.filter(|at| !is_over(*at, pause, now));
        }
        self.release(now)
    }

    /// Ends the text and gives all that is left, at once. After this, the next text of the answer can start.
    pub fn finish(&mut self, end: End) -> Vec<Op> {
        let mut ops = std::mem::take(&mut self.ready);
        ops.extend(self.cutter.finish(end));
        *self = Self::new(self.cutter.clone(), self.timing);
        ops
    }

    /// The number that the next block gets.
    #[must_use]
    pub fn next_block(&self) -> u64 {
        self.cutter.next_block()
    }

    /// Gives back the cutter, and the operations that did not go out yet. Together they are the state that another
    /// process needs.
    #[must_use]
    pub fn into_parts(self) -> (Cutter, Vec<Op>) {
        (self.cutter, self.ready)
    }

    fn has_text(&self) -> bool {
        !self.ready.is_empty() || self.cutter.is_waiting()
    }

    fn can_release(&self) -> bool {
        self.solid > 0 || (self.forced && !self.ready.is_empty())
    }

    /// When the open text has waited long enough.
    fn flush_at(&self) -> Option<Instant> {
        if self.late {
            return None;
        }
        let waits = self.waits?;
        let longest = if self.started {
            self.timing.longest
        } else {
            self.timing.first
        };
        let from = self.released.map_or(waits, |released| released.max(waits));
        let pause = self.arrived.map(|at| at.checked_add(self.timing.pause));
        // A time that no clock can show never comes.
        let ends = [from.checked_add(longest), pause.flatten()];
        ends.into_iter().flatten().min()
    }

    fn flush(&mut self) {
        let ops = self.cutter.flush();
        self.late = !has_text(&ops) && self.cutter.is_waiting();
        self.add(ops);
        self.forced = self.late || !self.ready.is_empty();
    }

    /// Takes operations of the cutter, and finds the titles among them.
    fn add(&mut self, ops: Vec<Op>) {
        let mut ops = ops.into_iter();
        while let Some(op) = ops.next() {
            if is_title(&op, ops.as_slice()) {
                self.ready.push(op);
                self.ready.extend(ops.by_ref().take(2));
                continue;
            }
            match (self.ready.last_mut(), op) {
                (
                    Some(Op::Text {
                        block,
                        text: before,
                    }),
                    Op::Text { block: same, text },
                ) if *block == same => {
                    before.push_str(&text);
                }
                (_, op) => self.ready.push(op),
            }
            self.solid = self.ready.len();
        }
    }

    fn release(&mut self, now: Instant) -> Vec<Op> {
        let gap = self.timing.gap;
        let free = self.released.is_none_or(|at| is_over(at, gap, now));
        // A reader prepares the place of a registered fence, so its start does not wait.
        let start = self.ready.iter().rposition(|op| {
            matches!(
                op,
                Op::Open {
                    kind: Kind::Whole,
                    ..
                }
            )
        });
        let count = match start {
            _ if free && self.forced => self.ready.len(),
            _ if free => self.solid,
            Some(at) => at + 1,
            None => 0,
        };
        if count == 0 {
            return Vec::new();
        }
        let ops: Vec<Op> = self.ready.drain(..count).collect();
        self.solid = self.solid.saturating_sub(count);
        if has_text(&ops) {
            self.released = Some(now);
            self.started = true;
        }
        if self.ready.is_empty() {
            self.forced = false;
        }
        if !self.has_text() {
            self.waits = None;
            self.late = false;
        }
        ops
    }
}

fn has_text(ops: &[Op]) -> bool {
    ops.iter().any(|op| matches!(op, Op::Text { .. }))
}

/// Whether an operation opens a title that is complete in the two operations after it.
fn is_title(op: &Op, next: &[Op]) -> bool {
    let (Op::Open { kind, .. }, [Op::Text { text, .. }, Op::Close { .. }, ..]) = (op, next) else {
        return false;
    };
    *kind == Kind::Heading || (*kind == Kind::Paragraph && is_bold_line(text))
}

/// Whether a paragraph is one line, and all of it is bold.
fn is_bold_line(text: &str) -> bool {
    let text = text.trim();
    ["**", "__"].into_iter().any(|sign| {
        text.strip_prefix(sign)
            .and_then(|text| text.strip_suffix(sign))
            .is_some_and(|text| !text.is_empty() && !text.contains(sign) && !text.contains('\n'))
    })
}

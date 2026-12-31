//! How often a caller looks for its answer.

use std::time::Duration;

/// How often and how long a caller looks for its answer.
///
/// The pause starts short and doubles, so a quick answer comes quickly and a slow one costs few reads. The default is a first pause
/// of 50 ms, at most 3 s between two reads, and 30 s in total.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Polling {
    /// The pause before the first read.
    pub first: Duration,
    /// The longest pause between two reads.
    pub longest: Duration,
    /// All pauses together. After it, the caller gets `response_timeout`; the turn itself goes on.
    pub limit: Duration,
}

impl Default for Polling {
    fn default() -> Self {
        Self {
            first: Duration::from_millis(50),
            longest: Duration::from_secs(3),
            limit: Duration::from_secs(30),
        }
    }
}

impl Polling {
    /// The default with another time limit.
    #[must_use]
    pub fn within(limit: Duration) -> Self {
        Self {
            limit,
            ..Self::default()
        }
        .checked()
    }

    /// Looks this many times, at least once, with the same pause before each read. A pause of zero is one second.
    #[must_use]
    pub fn every(pause: Duration, reads: u32) -> Self {
        let pause = if pause.is_zero() {
            Duration::from_secs(1)
        } else {
            pause
        };
        Self {
            first: pause,
            longest: pause,
            limit: pause.saturating_mul(reads.max(1)),
        }
    }

    /// The same without values that make a loop without a pause, or no read at all.
    pub(crate) fn checked(mut self) -> Self {
        if self.first.is_zero() {
            self.first = Self::default().first;
        }
        self.longest = self.longest.max(self.first);
        if self.limit.is_zero() {
            self.limit = self.first;
        }
        self
    }

    /// The pauses. All of them together are the limit.
    pub(crate) fn pauses(self) -> impl Iterator<Item = Duration> {
        let (mut next, mut rest) = (self.first, self.limit);
        std::iter::from_fn(move || {
            let pause = next.min(rest);
            rest = rest.saturating_sub(pause);
            next = next.saturating_mul(2).min(self.longest);
            (!pause.is_zero()).then_some(pause)
        })
    }
}

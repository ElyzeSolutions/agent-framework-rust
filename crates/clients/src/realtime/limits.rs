//! When the model must answer without tools.

use super::Rules;

/// Counts since the person said something.
pub(super) struct Limits {
    max_rounds: u32,
    max_failed_rounds: u32,
    /// The number of the last round. It never goes back, so a tool that ends late belongs to its own turn.
    round: u32,
    /// The last round before this turn of the person.
    start: u32,
    /// The answer of the last round. An answer with several calls is one round.
    answer: Option<String>,
    failed_rounds: u32,
    /// The last round with a failure.
    failed: u32,
    /// The last round with a good call and no failure so far, or 0. It is a good round when the next one starts.
    good: u32,
    is_reached: bool,
}

impl Limits {
    pub(super) fn new(rules: &Rules) -> Self {
        Self {
            max_rounds: rules.max_rounds,
            max_failed_rounds: rules.max_failed_rounds,
            round: 0,
            start: 0,
            answer: None,
            failed_rounds: 0,
            failed: 0,
            good: 0,
            is_reached: false,
        }
    }

    /// The person says something.
    pub(super) fn begin_turn(&mut self) {
        self.start = self.round;
        self.answer = None;
        self.failed_rounds = 0;
        self.good = 0;
        self.is_reached = false;
    }

    /// The model calls tools in this answer.
    pub(super) fn begin_round(&mut self, answer: Option<&String>) {
        if answer.is_none() || self.answer.as_ref() != answer {
            self.round = self.round.saturating_add(1);
            self.answer = answer.cloned();
        }
    }

    /// The round of a call, or nothing when it must not run any more.
    pub(super) fn place(&mut self) -> Option<u32> {
        self.is_reached |= self.round.saturating_sub(self.start) > self.max_rounds;
        (!self.is_reached).then_some(self.round)
    }

    /// A call of this round ended.
    pub(super) fn end(&mut self, round: u32, is_failure: bool) {
        // One failure makes the whole round a failed one.
        if round <= self.start || self.failed == round {
            return;
        }
        if self.good != 0 && self.good != round {
            self.failed_rounds = 0;
        }
        self.good = if is_failure { 0 } else { round };
        if is_failure {
            self.failed = round;
            self.failed_rounds = self.failed_rounds.saturating_add(1);
            self.is_reached |= self.failed_rounds >= self.max_failed_rounds;
        }
    }

    /// A tool of this round asks for the answer.
    pub(super) fn reach(&mut self, round: u32) {
        self.is_reached |= round > self.start;
    }

    /// The model must answer without tools.
    pub(super) fn is_reached(&self) -> bool {
        self.is_reached
    }
}

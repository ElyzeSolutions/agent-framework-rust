//! Finds settings of a scenario that do not fit together.

use std::collections::BTreeSet;

use crate::answer::Answer;
use crate::scenario::{Mode, Scenario, Stop, Tool, Turn};

impl Scenario {
    /// Finds settings that do not fit together.
    ///
    /// # Errors
    ///
    /// Returns the reason as text.
    pub fn check(&self) -> Result<(), String> {
        if self.why.trim().is_empty() {
            return Err("\"why\" is empty".to_owned());
        }
        if self.modes.is_empty() || self.turns.is_empty() {
            return Err("it needs a mode and a turn".to_owned());
        }
        let mut names = BTreeSet::new();
        for tool in &self.agent.tools {
            tool.check()?;
            if !names.insert(tool.name.as_str()) {
                return Err(format!("the tool {} is there twice", tool.name));
            }
        }
        for (index, turn) in self.turns.iter().enumerate() {
            turn.check(self)
                .map_err(|reason| format!("turn {index}: {reason}"))?;
        }
        Ok(())
    }
}

impl Tool {
    fn check(&self) -> Result<(), String> {
        let does_something = self.result.is_some() || !self.results.is_empty();
        if self.host_answers == does_something {
            return Err(format!(
                "the tool {} needs a result or \"host_answers\", not both",
                self.name
            ));
        }
        if self.result.is_some() && !self.results.is_empty() {
            return Err(format!(
                "the tool {} has \"result\" and \"results\"",
                self.name
            ));
        }
        for result in self.result.iter().chain(&self.results) {
            let kinds = [
                result.value.is_some(),
                result.contents.is_some(),
                result.error.is_some(),
            ];
            if kinds.into_iter().filter(|kind| *kind).count() != 1 {
                return Err(format!(
                    "a result of the tool {} needs one of value, contents and error",
                    self.name
                ));
            }
        }
        Ok(())
    }
}

impl Turn {
    fn check(&self, scenario: &Scenario) -> Result<(), String> {
        if self.input.is_none() && self.approvals.is_empty() && self.host_results.is_empty() {
            return Err("it has no input, no decision and no result of the host".to_owned());
        }
        let stream = scenario
            .modes
            .iter()
            .any(|mode| self.mode.unwrap_or(*mode) == Mode::Whole);
        if stream && matches!(self.stop, Some(Stop::AfterUpdates(_))) {
            return Err("\"after_updates\" needs a stream".to_owned());
        }
        for answer in &self.model {
            answer.check()?;
        }
        Ok(())
    }
}

impl Answer {
    fn check(&self) -> Result<(), String> {
        let ends = [
            self.incomplete.is_some(),
            self.failed.is_some(),
            self.error_event.is_some(),
        ];
        if ends.into_iter().filter(|end| *end).count() > 1 {
            return Err("an answer has one end: incomplete, failed or error_event".to_owned());
        }
        let alone = usize::from(self.raw.is_some()) + usize::from(self.http_error.is_some());
        if alone > 1 || (alone == 1 && !self.items.is_empty()) {
            return Err("raw and http_error stand alone".to_owned());
        }
        if alone == 0
            && self.items.is_empty()
            && self.failed.is_none()
            && self.error_event.is_none()
        {
            return Err("an answer needs items".to_owned());
        }
        Ok(())
    }
}

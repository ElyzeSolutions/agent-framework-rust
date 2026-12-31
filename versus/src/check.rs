//! Finds settings of a scenario that do not fit together.

use std::collections::BTreeSet;

use crate::answer::Answer;
use crate::scenario::{Agent, Mode, Scenario, Stop, Tool, Turn};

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
        self.agent.check()?;
        for agent in self.workflow.iter().flat_map(|workflow| &workflow.agents) {
            agent.check()?;
            if agent.name.is_none() {
                return Err("an agent of a workflow needs a name".to_owned());
            }
        }
        for (index, turn) in self.turns.iter().enumerate() {
            turn.check(self)
                .and_then(|()| self.check_time_after_a_stop(turn, self.turns.get(index + 1)))
                .map_err(|reason| format!("turn {index}: {reason}"))?;
        }
        Ok(())
    }

    /// A tool that goes on after the caller left is only visible when it ends before the scenario ends.
    fn check_time_after_a_stop(&self, turn: &Turn, next: Option<&Turn>) -> Result<(), String> {
        let Some(Stop::WhenToolStarts(name)) = &turn.stop else {
            return Ok(());
        };
        let tools = self.agent.tools.iter().filter(|tool| tool.name == *name);
        let results = tools.flat_map(|tool| tool.result.iter().chain(&tool.results));
        let work = results.map(|result| result.delay_ms).max().unwrap_or(0);
        let answers = next.into_iter().flat_map(|next| &next.model);
        let time: u64 = answers.map(|answer| answer.delay_ms).sum();
        if work == 0 || time <= 2 * work {
            return Err(
                "a tool that goes on after \"when_tool_starts\" stays hidden. The tool needs a \"delay_ms\", and the \
                 model needs more than twice this time in the next turn"
                    .to_owned(),
            );
        }
        Ok(())
    }
}

impl Agent {
    fn check(&self) -> Result<(), String> {
        let mut names = BTreeSet::new();
        for tool in &self.tools {
            tool.check()?;
            if !names.insert(tool.name.as_str()) {
                return Err(format!("the tool {} is there twice", tool.name));
            }
        }
        for tool in self.mcp.iter().flat_map(|server| &server.tools) {
            if tool.result.is_some() == tool.error.is_some() {
                return Err(format!("the tool {} needs a result or an error", tool.name));
            }
        }
        Ok(())
    }
}

impl Tool {
    fn check(&self) -> Result<(), String> {
        let does_something = self.result.is_some() || !self.results.is_empty();
        let work = [self.host_answers, does_something, self.agent.is_some()];
        if work.into_iter().filter(|work| *work).count() != 1 {
            return Err(format!(
                "the tool {} needs one of a result, \"agent\" and \"host_answers\"",
                self.name
            ));
        }
        if let Some(agent) = &self.agent {
            agent.check()?;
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

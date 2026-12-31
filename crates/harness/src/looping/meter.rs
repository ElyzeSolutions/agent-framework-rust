//! Counts what the rounds of a loop used.

use std::time::Duration;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ContentKind, Error, ErrorKind, JsonMap, MergeMode, Result,
    UsageDetails,
};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::budget::{LoopBudget, Pricing, amount};
use super::{BUDGET_REPORT, TIME_OVER};

/// What a loop used. It is in the property `loop_budget` of the answer of a loop with a budget.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LoopReport {
    /// The tokens of earlier runs, as the budget says.
    pub current_tokens: u64,
    /// The cost of earlier runs, as the budget says.
    pub current_cost: f64,
    /// The tokens of this run. `None`: a round did not say how many it used.
    pub run_tokens: Option<u64>,
    /// The cost of this run. `None`: the cost of a round is not known.
    pub run_cost: Option<f64>,
    /// How long the run took.
    pub elapsed_seconds: f64,
    /// The tokens of the rounds that said it, when [`run_tokens`](Self::run_tokens) is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_run_tokens: Option<u64>,
    /// The cost of the rounds that have one, when [`run_cost`](Self::run_cost) is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_run_cost: Option<f64>,
    /// The tokens of the round that the time limit stopped, as far as the stream told them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupted_tokens: Option<u64>,
}

impl LoopReport {
    /// The report in the answer of a loop.
    #[must_use]
    pub fn of(answer: &AgentResponse) -> Option<Self> {
        Self::deserialize(answer.additional_properties.get(BUDGET_REPORT)?).ok()
    }

    pub(super) fn write(&self, properties: &mut JsonMap) {
        // All parts are numbers that JSON has, because each cost is checked.
        if let Ok(report) = serde_json::to_value(self) {
            properties.insert(BUDGET_REPORT.to_owned(), report);
        }
    }
}

/// The counts of one run of a loop.
pub(super) struct Meter {
    budget: LoopBudget,
    started: Instant,
    tokens: u64,
    has_all_tokens: bool,
    cost: f64,
    has_all_costs: bool,
    has_a_cost: bool,
    /// What the stream of the round that works told so far.
    live: UsageDetails,
}

impl Meter {
    /// The time begins now.
    pub(super) fn start(budget: LoopBudget) -> Self {
        Self {
            started: Instant::now(),
            tokens: 0,
            has_all_tokens: true,
            cost: 0.0,
            has_all_costs: budget.prices.is_some(),
            has_a_cost: false,
            live: UsageDetails::new(),
            budget,
        }
    }

    /// When the time is over. `None` without a limit, and for a limit that is longer than a clock can count.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.started.checked_add(self.budget.max_duration?)
    }

    pub(super) fn is_time_over(&self) -> bool {
        self.deadline().is_some_and(|end| Instant::now() >= end)
    }

    /// The first limit that is reached: the time, then the tokens, then the cost. An unknown count reaches no limit.
    pub(super) fn exit_reason(&self) -> Option<&'static str> {
        let budget = &self.budget;
        let tokens = self
            .has_all_tokens
            .then(|| budget.spent_tokens.saturating_add(self.tokens));
        let cost = self.has_all_costs.then_some(budget.spent_cost + self.cost);
        if self.is_time_over() {
            Some(TIME_OVER)
        } else if reaches(tokens, budget.max_tokens) {
            Some("token_budget_exceeded")
        } else if reaches(cost, budget.max_cost) {
            Some("cost_budget_exceeded")
        } else {
            None
        }
    }

    /// Notes the counts in an update of the round that works, before they are joined with the ones of earlier rounds.
    pub(super) fn see(&mut self, update: &AgentResponseUpdate) {
        for content in &update.contents {
            let ContentKind::Usage(usage) = &content.kind else {
                continue;
            };
            if content.merge_mode == Some(MergeMode::Replace) {
                self.live = UsageDetails::new();
            }
            for (name, count) in usage.usage_details.iter() {
                if let Some(count) = count.filter(|count| *count >= 0) {
                    let before = self.live.get(name).unwrap_or_default();
                    self.live.set(name.to_owned(), before.saturating_add(count));
                }
            }
        }
    }

    /// Counts a round that ended. An answer that waits for a person can come without counts.
    pub(super) fn count(&mut self, answer: &AgentResponse, is_waiting: bool) -> Result<()> {
        self.live = UsageDetails::new();
        let mut usage = answer.usage_details.clone().unwrap_or_default();
        for name in &answer.unmeasured_usage_counts {
            // The sum of several model calls has a 0 for a count that nobody measured.
            if usage.get(name) == Some(0) {
                usage.set(name.clone(), None);
            }
        }
        let refuse = |text| Err(Error::new(ErrorKind::AgentInvalidResponse, text));
        match tokens_of(&usage) {
            Some(tokens) => self.tokens = self.tokens.saturating_add(tokens),
            None if self.budget.max_tokens.is_some() && !is_waiting => {
                return refuse(
                    "Cannot evaluate max_tokens: the agent loop iteration did not report total tokens or both input and output \
                     tokens.",
                );
            }
            None => self.has_all_tokens = false,
        }
        let has_counts = usage.iter().any(|(_, count)| count.is_some());
        let cost = match &self.budget.prices {
            Some(Pricing::Function(price)) if has_counts || !is_waiting => {
                Some(amount(price(answer)?, "The cost of a round")?)
            }
            Some(Pricing::PerMillion(prices)) if has_counts || !is_waiting => {
                prices.cost_of(&usage)?
            }
            _ => None,
        };
        match cost {
            Some(cost) => {
                self.cost = amount(self.cost + cost, "Estimated cost")?;
                self.has_a_cost = true;
            }
            None if self.budget.max_cost.is_some() && !is_waiting => {
                return refuse(
                    "Cannot evaluate max_cost: rate-map pricing requires both input and output token counts.",
                );
            }
            None => self.has_all_costs = false,
        }
        Ok(())
    }

    pub(super) fn report(&self) -> LoopReport {
        LoopReport {
            current_tokens: self.budget.spent_tokens,
            current_cost: self.budget.spent_cost,
            run_tokens: self.has_all_tokens.then_some(self.tokens),
            run_cost: self.has_all_costs.then_some(self.cost),
            elapsed_seconds: self.started.elapsed().as_secs_f64(),
            known_run_tokens: (!self.has_all_tokens && self.tokens > 0).then_some(self.tokens),
            known_run_cost: (!self.has_all_costs && self.has_a_cost).then_some(self.cost),
            interrupted_tokens: None,
        }
    }

    /// The error of a run whose time was over while a round worked.
    pub(super) fn time_is_over(&self) -> Error {
        let mut report = self.report();
        report.interrupted_tokens = tokens_of(&self.live);
        let text = "The agent loop duration budget expired during streaming.";
        Error::new(ErrorKind::TimedOut, text).with_detail(report)
    }

    /// The line for the model, if the budget wants one.
    pub(super) fn status(&self) -> Option<String> {
        if !self.budget.tells_model {
            return None;
        }
        let budget = &self.budget;
        let or_unknown = |text: Option<String>| text.unwrap_or_else(|| "unknown".to_owned());
        let tokens = budget.spent_tokens.saturating_add(self.tokens);
        let mut tokens = or_unknown(self.has_all_tokens.then(|| tokens.to_string()));
        let cost = short(budget.spent_cost + self.cost);
        let mut cost = or_unknown(self.has_all_costs.then_some(cost));
        let mut time = format!("{:.2}", self.started.elapsed().as_secs_f64());
        let limit = |shown: &mut String, limit: Option<String>| {
            if let Some(limit) = limit {
                shown.push_str(" / ");
                shown.push_str(&limit);
            }
        };
        limit(
            &mut tokens,
            budget.max_tokens.map(|limit| limit.to_string()),
        );
        limit(&mut cost, budget.max_cost.map(short));
        let seconds = budget.max_duration.as_ref().map(Duration::as_secs_f64);
        limit(&mut time, seconds.map(short));
        Some(format!(
            "Loop budget: tokens {tokens}; estimated cost {cost}; elapsed seconds {time}."
        ))
    }
}

fn reaches<T: PartialOrd>(used: Option<T>, limit: Option<T>) -> bool {
    matches!((used, limit), (Some(used), Some(limit)) if used >= limit)
}

/// The total, or input and output together.
fn tokens_of(usage: &UsageDetails) -> Option<u64> {
    let count = |name| usage.get(name).and_then(|count| u64::try_from(count).ok());
    if usage.get(UsageDetails::TOTAL).is_some() {
        return count(UsageDetails::TOTAL);
    }
    count(UsageDetails::INPUT)?.checked_add(count(UsageDetails::OUTPUT)?)
}

/// A number with at most six digits that count.
fn short(value: f64) -> String {
    let shown = format!("{value:.5e}");
    let rounded: f64 = shown.parse().unwrap_or(value);
    rounded.to_string()
}

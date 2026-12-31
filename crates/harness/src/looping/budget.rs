//! How much a loop may use.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Result, UsageDetails};

/// The limits of one run of a loop.
///
/// The loop ends when what it used **reaches** a limit. It counts after each round, so one round can go over a limit. Only the time is
/// different in a stream: there it also stops a round that works, and the run ends with an error of the kind
/// [`ErrorKind::TimedOut`] that has a [`LoopReport`](super::LoopReport) as its detail.
///
/// Only the model calls of the agent count, and not the ones of a judge or of agents that its tools call.
///
/// ```
/// use agent_framework_harness::looping::{LoopBudget, Prices};
///
/// let budget = LoopBudget {
///     max_tokens: Some(200_000),
///     max_cost: Some(1.5),
///     prices: Some(Prices { default: 2.0, output: Some(8.0), ..Prices::default() }.into()),
///     ..LoopBudget::default()
/// };
/// ```
#[derive(Debug, Clone, Default)]
pub struct LoopBudget {
    /// The most tokens, together with [`spent_tokens`](Self::spent_tokens).
    pub max_tokens: Option<u64>,
    /// The highest cost, together with [`spent_cost`](Self::spent_cost). It needs prices.
    pub max_cost: Option<f64>,
    /// The longest time. It begins when somebody reads the first part of the run.
    pub max_duration: Option<Duration>,
    /// Tokens that earlier runs used.
    pub spent_tokens: u64,
    /// What earlier runs cost.
    pub spent_cost: f64,
    /// What the tokens cost.
    pub prices: Option<Pricing>,
    /// The model reads before each later round what was used and what the limits are.
    pub tells_model: bool,
}

/// Prices for one million tokens, in the currency of the limit. A kind without a price costs the default.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Prices {
    /// The price of each kind that has none of its own.
    pub default: f64,
    /// Input tokens that did not come from a cache.
    pub input: Option<f64>,
    /// Output tokens without the ones of the reasoning.
    pub output: Option<f64>,
    /// Input tokens from the cache.
    pub cache_read: Option<f64>,
    /// Input tokens that were written into the cache.
    pub cache_creation: Option<f64>,
    /// Output tokens of the reasoning.
    pub reasoning: Option<f64>,
}

/// The price of one round.
type PriceOf = Arc<dyn Fn(&AgentResponse) -> Result<f64> + Send + Sync>;

/// How the cost of a round is found.
#[derive(Clone)]
#[non_exhaustive]
pub enum Pricing {
    /// By the number of tokens.
    PerMillion(Prices),
    /// A function gives the cost of the answer of one round.
    Function(PriceOf),
}

impl Pricing {
    /// A function that gives the cost of the answer of one round. It is asked one time for each round.
    pub fn function(price: impl Fn(&AgentResponse) -> f64 + Send + Sync + 'static) -> Self {
        Self::Function(Arc::new(move |answer| Ok(price(answer))))
    }
}

impl From<Prices> for Pricing {
    fn from(prices: Prices) -> Self {
        Self::PerMillion(prices)
    }
}

impl fmt::Debug for Pricing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PerMillion(prices) => f.debug_tuple("PerMillion").field(prices).finish(),
            Self::Function(_) => f.write_str("Function(..)"),
        }
    }
}

impl LoopBudget {
    /// Looks for a value that cannot be a limit.
    pub(super) fn check(&self) -> Result<()> {
        amount(self.spent_cost, "spent_cost")?;
        if let Some(cost) = self.max_cost {
            amount(cost, "max_cost")?;
            if self.prices.is_none() {
                let text = "The limit `max_cost` needs `prices`.";
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
        }
        match &self.prices {
            Some(Pricing::PerMillion(prices)) => prices.check(),
            _ => Ok(()),
        }
    }
}

impl Prices {
    fn check(&self) -> Result<()> {
        let all = [
            ("default", Some(self.default)),
            ("input", self.input),
            ("output", self.output),
            ("cache_read", self.cache_read),
            ("cache_creation", self.cache_creation),
            ("reasoning", self.reasoning),
        ];
        for (name, price) in all {
            amount(price.unwrap_or_default(), &format!("The price `{name}`"))?;
        }
        Ok(())
    }

    /// The cost of these tokens. `None`: the counts are not known.
    pub(super) fn cost_of(&self, usage: &UsageDetails) -> Result<Option<f64>> {
        let count = |name| match usage.get(name) {
            None => Ok(None),
            Some(count) => u64::try_from(count).map(Some).map_err(|_| {
                let text = format!("Cannot price agent loop usage: invalid {name}.");
                Error::new(ErrorKind::AgentInvalidResponse, text)
            }),
        };
        let (input, output) = (count(UsageDetails::INPUT)?, count(UsageDetails::OUTPUT)?);
        let read = count(UsageDetails::CACHE_READ)?.unwrap_or_default();
        let created = count(UsageDetails::CACHE_CREATION)?.unwrap_or_default();
        let reasoning = count(UsageDetails::REASONING)?.unwrap_or_default();
        let (Some(input), Some(output)) = (input, output) else {
            return Ok(None);
        };
        let plain = input
            .checked_sub(read)
            .and_then(|rest| rest.checked_sub(created));
        let (Some(plain), Some(written)) = (plain, output.checked_sub(reasoning)) else {
            let text = "Cannot price agent loop usage: token subsets exceed their parent counts.";
            return Err(Error::new(ErrorKind::AgentInvalidResponse, text));
        };
        let parts = [
            (plain, self.input),
            (written, self.output),
            (read, self.cache_read),
            (created, self.cache_creation),
            (reasoning, self.reasoning),
        ];
        let cost = parts.into_iter().map(|(count, price)| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "nobody counts 2^53 tokens in one round"
            )]
            let millions = count as f64 / 1_000_000.0;
            millions * price.unwrap_or(self.default)
        });
        amount(cost.sum(), "Estimated cost").map(Some)
    }
}

/// A cost must be a number that one can add and compare.
pub(super) fn amount(value: f64, name: &str) -> Result<f64> {
    if value.is_finite() && value >= 0.0 {
        return Ok(value);
    }
    let text = format!("{name} must be finite and non-negative.");
    Err(Error::new(ErrorKind::InvalidValue, text))
}

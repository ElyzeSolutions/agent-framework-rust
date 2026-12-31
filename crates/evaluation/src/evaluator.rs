//! Something that scores items.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, StopToken};

use crate::{EvalItem, EvalResults};

/// Scores items: a service, another model, or checks of this program.
///
/// The evaluator decides what it measures. It can look at the items for it, for example at their tools.
pub trait Evaluator: Send + Sync {
    /// The name. The results have it as their provider.
    fn name(&self) -> &str;

    /// Scores all items. To drop the future is the fast way to stop it.
    ///
    /// Items that are not good are no error: the results say it. An error means that there are no results.
    fn evaluate<'a>(
        &'a self,
        items: &'a [EvalItem],
        context: &'a EvalContext,
    ) -> BoxFuture<'a, Result<EvalResults>>;
}

#[deny(clippy::missing_trait_methods)]
impl<E: Evaluator + ?Sized> Evaluator for Arc<E> {
    fn name(&self) -> &str {
        self.as_ref().name()
    }

    fn evaluate<'a>(
        &'a self,
        items: &'a [EvalItem],
        context: &'a EvalContext,
    ) -> BoxFuture<'a, Result<EvalResults>> {
        self.as_ref().evaluate(items, context)
    }
}

/// Facts about one run of an evaluator.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct EvalContext {
    /// The name of the run, for a person.
    pub name: String,
    /// Stops the run in order: the evaluator gives an error of the kind `Cancelled`.
    pub stop: StopToken,
}

impl EvalContext {
    /// A run with this name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            stop: StopToken::new(),
        }
    }

    /// Stops the run when this token stops.
    #[must_use]
    pub fn with_stop(mut self, stop: &StopToken) -> Self {
        self.stop = stop.clone();
        self
    }
}

//! A part of a function workflow whose result is kept.

use std::any::TypeId;
use std::sync::Arc;

use agent_framework_core::BoxFuture;

use super::RunContext;
use super::key::Identity;
use crate::BoxError;

type Work<I, T> = dyn Fn(I, RunContext) -> BoxFuture<'static, Result<T, BoxError>> + Send + Sync;
type Key<I> = dyn Fn(&I) -> String + Send + Sync;

/// A part of a [`FunctionWorkflow`](crate::FunctionWorkflow) that has an effect or that costs time, for example a call of a model.
///
/// The workflow keeps the result of each call. When its function starts again, the call gives the kept result and does not run.
/// The call is found again by the name of the step, its version and its input. So:
///
/// - Give each step of a workflow a name of its own.
/// - Everything that changes the result must be in the input, not in a captured variable.
/// - Change the version when the code of the step gives other results than before.
///
/// ```
/// use agent_framework_workflows::{RunContext, Step};
///
/// # async fn example() -> Result<(), agent_framework_workflows::BoxError> {
/// let double = Step::new("double", |number: i64, _: RunContext| async move { Ok(number * 2) });
/// // A step is also a normal function.
/// assert_eq!(double.call(21).await?, 42);
/// # Ok(())
/// # }
/// ```
pub struct Step<I, T> {
    name: Arc<str>,
    version: Arc<str>,
    code: TypeId,
    work: Arc<Work<I, T>>,
    key: Option<Arc<Key<I>>>,
}

impl<I, T> Step<I, T> {
    /// Makes a step out of an async function.
    pub fn new<F, R>(name: impl Into<Arc<str>>, work: F) -> Self
    where
        F: Fn(I, RunContext) -> R + Send + Sync + 'static,
        R: Future<Output = Result<T, BoxError>> + Send + 'static,
    {
        Self {
            name: name.into(),
            version: "".into(),
            code: TypeId::of::<F>(),
            work: Arc::new(move |input, run| Box::pin(work(input, run))),
            key: None,
        }
    }

    /// The version of the code. Kept results of another version are refused.
    #[must_use]
    pub fn version(mut self, version: impl Into<Arc<str>>) -> Self {
        self.version = version.into();
        self
    }

    /// Finds a call again by this text and not by its whole input. The text must be different for each call in one run.
    #[must_use]
    pub fn key(mut self, key: impl Fn(&I) -> String + Send + Sync + 'static) -> Self {
        self.key = Some(Arc::new(key));
        self
    }

    /// The name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn shared_name(&self) -> Arc<str> {
        Arc::clone(&self.name)
    }

    pub(super) fn identity(&self, input: &I) -> Identity<'_> {
        Identity {
            name: &self.name,
            version: &self.version,
            code: self.code,
            key: self.key.as_ref().map(|key| key(input)),
        }
    }

    pub(super) fn work(
        &self,
        input: I,
        run: RunContext,
    ) -> BoxFuture<'static, Result<T, BoxError>> {
        (self.work)(input, run)
    }

    /// Runs the step without a workflow. Nothing is kept, and it cannot ask the outside.
    ///
    /// # Errors
    ///
    /// The step fails.
    pub async fn call(&self, input: I) -> Result<T, BoxError> {
        self.work(input, RunContext::detached()).await
    }
}

impl<I, T> Clone for Step<I, T> {
    fn clone(&self) -> Self {
        Self {
            name: Arc::clone(&self.name),
            version: Arc::clone(&self.version),
            code: self.code,
            work: Arc::clone(&self.work),
            key: self.key.clone(),
        }
    }
}

impl<I, T> std::fmt::Debug for Step<I, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Step")
            .field("name", &self.name)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

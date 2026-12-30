//! Tools: what a model can call.

mod arguments;
mod build;
mod context;
mod error;
mod list;
mod output;
mod properties;
mod schema;
mod spec;

use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_types::{Content, JsonMap};
use serde_json::Value;

pub use context::ToolContext;
pub use error::{ArgumentError, ToolError};
pub use list::{LiveTools, join_tools};
pub use output::{IntoToolOutput, Json};
pub use properties::ResultProperties;
pub use schema::canonical_schema;
#[cfg(feature = "schema")]
pub use schema::schema_of;
pub use spec::{ToolEffect, ToolGroup, ToolVisibility};

use crate::BoxFuture;

/// The code of a tool. Most tools are async functions, see [`Tool::new`]. Implement the trait for a tool with a type of its own.
pub trait ToolBody: Send + Sync {
    /// Runs the tool. The arguments passed the check of the schema.
    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>>;
}

/// Whether a tool can run beside other tools of the same answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Execution {
    /// At the same time as others.
    #[default]
    Parallel,
    /// Alone. It waits for all earlier calls, and later calls wait for it.
    Exclusive,
}

/// Facts about a tool. [`ToolSpec::new`] makes them with the usual values.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ToolSpec {
    /// The name for the model.
    pub name: String,
    /// The description for the model.
    pub description: String,
    /// The JSON schema of the arguments. The keys are sorted at each depth, so each process sends the same bytes.
    pub parameters: Arc<Value>,
    /// A person must say yes before each call.
    pub needs_approval: bool,
    /// A free tag. A client can map it to a tool of its service, for example `shell`.
    pub kind: Option<String>,
    /// Beside others, or alone.
    pub execution: Execution,
    /// The call counts for the limit of tool calls of a run.
    pub counts: bool,
    /// The most calls in the life of the tool.
    pub max_calls: Option<u32>,
    /// The most failed calls in the life of the tool.
    pub max_failures: Option<u32>,
    /// The tools that this one belongs to.
    pub group: Option<ToolGroup>,
    /// When the model sees the tool.
    pub visibility: ToolVisibility,
    /// What the tool does to the world.
    pub effect: ToolEffect,
    /// The most tokens of one result for the model. `None` is no limit.
    pub result_limit: Option<NonZeroU32>,
    /// JSON of the program. The model never sees it.
    pub additional_properties: JsonMap,
}

/// Who runs a tool.
#[derive(Clone)]
pub enum ToolRunner {
    /// This program.
    Local(Arc<dyn ToolBody>),
    /// The host of the program, for example a browser. The run pauses and gives the call to it.
    Host,
    /// The model service, for example a web search. The JSON goes to it as it is.
    Service(Arc<JsonMap>),
}

#[derive(Debug, Default)]
struct Counters {
    calls: AtomicU32,
    failures: AtomicU32,
}

#[derive(Clone)]
struct Inner {
    spec: ToolSpec,
    runner: ToolRunner,
    counters: Arc<Counters>,
}

/// A tool. A copy is the same tool: it shares the code and the counters.
#[derive(Clone)]
pub struct Tool(Arc<Inner>);

impl Tool {
    /// A tool of these parts.
    #[must_use]
    pub fn from_parts(spec: ToolSpec, runner: ToolRunner) -> Self {
        Self(Arc::new(Inner {
            spec,
            runner,
            counters: Arc::default(),
        }))
    }

    /// Facts about the tool.
    #[must_use]
    pub fn spec(&self) -> &ToolSpec {
        &self.0.spec
    }

    /// The name for the model. A tool of the service can have none.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.spec.name
    }

    /// Who runs the tool.
    #[must_use]
    pub fn runner(&self) -> &ToolRunner {
        &self.0.runner
    }

    /// True when both are the same tool. Two tools with equal facts are two tools.
    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// How many times the tool ran.
    #[must_use]
    pub fn call_count(&self) -> u32 {
        self.0.counters.calls.load(Ordering::Acquire)
    }

    /// How many times the tool failed.
    #[must_use]
    pub fn failure_count(&self) -> u32 {
        self.0.counters.failures.load(Ordering::Acquire)
    }

    /// Sets both counters to 0.
    pub fn reset_counts(&self) {
        self.0.counters.calls.store(0, Ordering::Release);
        self.0.counters.failures.store(0, Ordering::Release);
    }

    /// Checks the arguments and runs the tool. It does not ask for an approval: a direct call is the decision of the caller.
    ///
    /// # Errors
    ///
    /// The arguments are wrong, a limit is reached, or the tool failed.
    pub async fn invoke(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> Result<Vec<Content>, ToolError> {
        let arguments = self.check_arguments(arguments)?;
        self.run(arguments, context).await
    }

    /// Checks the arguments and converts them to the types of the schema. Wrong arguments change no counter.
    ///
    /// # Errors
    ///
    /// The arguments do not fit the schema.
    pub fn check_arguments(&self, arguments: JsonMap) -> Result<JsonMap, ToolError> {
        arguments::check(&self.0.spec, arguments)
    }

    /// Runs the tool with arguments that are checked already.
    ///
    /// # Errors
    ///
    /// A limit is reached, or the tool failed.
    pub async fn run(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> Result<Vec<Content>, ToolError> {
        let ToolRunner::Local(body) = &self.0.runner else {
            return Err(ToolError::Refused(format!(
                "Function '{}' is declaration only and cannot be invoked.",
                self.name()
            )));
        };
        self.reserve()?;
        let output = body.call(arguments, context).await;
        if matches!(output, Err(ToolError::Failed(_))) {
            self.0.counters.failures.fetch_add(1, Ordering::AcqRel);
        }
        output
    }

    /// Checks the limits and counts the call in one step, so parallel calls cannot pass a limit.
    fn reserve(&self) -> Result<(), ToolError> {
        let Inner { spec, counters, .. } = &*self.0;
        let limit = spec.max_calls.unwrap_or(u32::MAX);
        let is_failing = || {
            spec.max_failures
                .is_some_and(|limit| counters.failures.load(Ordering::Acquire) >= limit)
        };
        let next = |count: u32| (count < limit && !is_failing()).then_some(count + 1);
        let counted = counters
            .calls
            .try_update(Ordering::AcqRel, Ordering::Acquire, next);
        let Err(count) = counted else {
            return Ok(());
        };
        let name = &spec.name;
        Err(ToolError::Refused(if count >= limit {
            format!(
                "Function '{name}' has reached its maximum invocation limit, you can no longer use this tool."
            )
        } else {
            format!(
                "Function '{name}' has reached its maximum exception limit, you tried to use this tool too many times and it kept failing."
            )
        }))
    }
}

impl fmt::Debug for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Tool({})", self.name())
    }
}

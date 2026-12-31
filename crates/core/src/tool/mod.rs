//! Tools: what a model can call.

mod arguments;
mod build;
mod compare;
mod context;
mod convert;
mod describe;
mod error;
mod exposed;
mod function;
mod json;
mod limits;
mod list;
mod memories;
mod output;
mod parts;
mod problem;
mod properties;
mod question;
mod saved;
mod schema;
mod source;
mod spec;
mod trace;

use std::collections::BTreeSet;
use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_types::{Content, JsonMap};
use serde_json::Value;
use tracing::Instrument;

pub use compare::same_arguments;
pub use context::ToolContext;
pub use describe::{DescriptionFormat, ParameterFormat, describe_parameters};
pub use error::{ArgumentError, ToolError};
pub use exposed::{ExposedTools, RecordTools};
pub use list::{IntoTools, LiveTools, join_tools};
pub use output::{IntoToolOutput, Json};
pub use properties::ResultProperties;
pub use question::ApprovalQuestion;
pub use schema::canonical_schema;
#[cfg(feature = "schema")]
pub use schema::schema_of;
pub use source::ToolSource;
pub use spec::{ToolEffect, ToolGroup, ToolVisibility};

use crate::{Agent, BoxFuture, StateId};
use trace::Trace;

/// The code of a tool. Most tools are async functions, see [`Tool::new`]. Implement the trait for a tool with a type of its own.
pub trait ToolBody: Send + Sync {
    /// Checks the arguments before the tool runs, and gives them back as the tool wants them. Without its own version it is
    /// [`ToolSpec::check`]. It can run more than one time for a call, so it must not have an effect.
    ///
    /// # Errors
    ///
    /// The arguments do not fit.
    fn check(&self, spec: &ToolSpec, arguments: JsonMap) -> Result<JsonMap, ArgumentError> {
        spec.check(arguments)
    }

    /// Runs the tool. The arguments passed the check.
    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>>;

    /// Runs the tool and gives its value as plain JSON. Without its own version it is made from the contents of `call`.
    fn call_raw(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Value, ToolError>> {
        let call = self.call(arguments, context);
        Box::pin(async move { Ok(output::contents_as_value(&call.await?)) })
    }

    /// The agent that does the work, when the tool is one.
    fn agent(&self) -> Option<&Arc<dyn Agent>> {
        None
    }

    /// The memories of the agents that the tool can start, see [`Agent::state_ids`]. A tool with other tools inside gives theirs.
    fn state_ids(&self) -> Vec<StateId> {
        self.agent().map_or_default(Agent::state_ids)
    }
}

/// Whether a tool can run beside other tools of the same answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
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
    /// A call also runs while another call of the same answer waits for the host, see [`Tool::immediate`].
    pub is_immediate: bool,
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
    /// The arguments that the program sets in each call, whatever the model or a person writes. The loop does not set them, the code of the
    /// tool does. A person who must say yes sees that the program sets them, see
    /// [`Content::shown_call`](agent_framework_types::Content::shown_call).
    pub forced_arguments: BTreeSet<String>,
    /// JSON of the program. The model never sees it.
    pub additional_properties: JsonMap,
}

/// Who runs a tool.
#[derive(Clone)]
#[non_exhaustive]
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
    pub fn from_parts(mut spec: ToolSpec, runner: ToolRunner) -> Self {
        spec.sort_parameters();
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

    /// The agent that does the work, when the tool is one. A changed copy of the tool still names it.
    #[must_use]
    pub fn agent(&self) -> Option<&Arc<dyn Agent>> {
        match &self.0.runner {
            ToolRunner::Local(body) => body.agent(),
            ToolRunner::Host | ToolRunner::Service(_) => None,
        }
    }

    /// The memories of the agents that the tool can start, see [`Agent::state_ids`]. Agents can be tools of each other.
    #[must_use]
    pub fn state_ids(&self) -> Vec<StateId> {
        match &self.0.runner {
            ToolRunner::Local(body) => memories::once(self, || body.state_ids()),
            ToolRunner::Host | ToolRunner::Service(_) => Vec::new(),
        }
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

    /// Sets both counters to 0. Nothing else does it: they count for all runs and all sessions that use the tool.
    pub fn reset_counts(&self) {
        self.0.counters.calls.store(0, Ordering::Release);
        self.0.counters.failures.store(0, Ordering::Release);
    }

    /// Checks the arguments and runs the tool. It does not ask for an approval: a direct call is the decision of the caller.
    ///
    /// # Errors
    ///
    /// The tool has no code here, the arguments are wrong, a limit is reached, or the tool failed.
    pub async fn invoke(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> Result<Vec<Content>, ToolError> {
        self.body()?;
        let arguments = self.check_arguments(arguments)?;
        self.run(arguments, context).await
    }

    /// The same as [`Tool::invoke`], and the answer is the plain value of the tool. A parser of the tool does not see it.
    ///
    /// # Errors
    ///
    /// See [`Tool::invoke`].
    pub async fn invoke_raw(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> Result<Value, ToolError> {
        self.body()?;
        let arguments = self.check_arguments(arguments)?;
        self.observe(
            arguments,
            None,
            context,
            |body, arguments, context| body.call_raw(arguments, context),
            trace::value_text,
        )
        .await
    }

    /// Checks the arguments and gives them back as the tool wants them. Wrong arguments change no counter.
    ///
    /// A tool with the schema of a Rust type converts values: `"3"` and `3.0` become `3` for a whole number. A tool with a schema of
    /// the program converts only `3.0`, see [`Tool::with_schema`].
    ///
    /// # Errors
    ///
    /// The arguments do not fit.
    pub fn check_arguments(&self, arguments: JsonMap) -> Result<JsonMap, ToolError> {
        let spec = &self.0.spec;
        Ok(match &self.0.runner {
            ToolRunner::Local(body) => body.check(spec, arguments)?,
            ToolRunner::Host | ToolRunner::Service(_) => spec.check(arguments)?,
        })
    }

    /// Runs the tool with arguments that are checked already.
    ///
    /// # Errors
    ///
    /// The tool has no code here, a limit is reached, or the tool failed.
    pub async fn run(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> Result<Vec<Content>, ToolError> {
        self.run_for(arguments, None, context).await
    }

    /// The same for arguments that nobody else may read. The telemetry gets `shown` in their place, and no text of an error: it can
    /// repeat an argument.
    pub(crate) async fn run_for(
        &self,
        arguments: JsonMap,
        shown: Option<&JsonMap>,
        context: ToolContext,
    ) -> Result<Vec<Content>, ToolError> {
        self.observe(
            arguments,
            shown,
            context,
            |body, arguments, context| body.call(arguments, context),
            |contents| trace::contents_text(contents),
        )
        .await
    }

    /// Runs the tool in its span. A tool that reached a limit has a span too, with the error.
    async fn observe<'a, T>(
        &'a self,
        arguments: JsonMap,
        shown: Option<&JsonMap>,
        context: ToolContext,
        call: impl FnOnce(&'a dyn ToolBody, JsonMap, ToolContext) -> BoxFuture<'a, Result<T, ToolError>>,
        show: fn(&T) -> String,
    ) -> Result<T, ToolError> {
        let body = self.body()?;
        let trace = Trace::start(self.spec(), &arguments, shown, &context);
        let work = async {
            self.reserve()?;
            self.count_failure(call(body, arguments, context).await)
        };
        let Some(trace) = trace else {
            return work.await;
        };
        let output = work.instrument(trace.span().clone()).await;
        trace.end(&output, show);
        output
    }

    fn body(&self) -> Result<&dyn ToolBody, ToolError> {
        if let ToolRunner::Local(body) = &self.0.runner {
            return Ok(body.as_ref());
        }
        let text = format!(
            "Function '{}' is declaration only and cannot be invoked.",
            self.name()
        );
        Err(ToolError::Refused(text))
    }

    fn count_failure<T>(&self, output: Result<T, ToolError>) -> Result<T, ToolError> {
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

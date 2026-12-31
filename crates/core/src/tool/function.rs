//! The code of a tool that is a Rust function.

use std::marker::PhantomData;
use std::sync::Arc;

use agent_framework_types::{Content, JsonMap};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::convert::Converter;
use super::problem::{find_broken_limit, find_problem};
use super::{ArgumentError, IntoToolOutput, ToolBody, ToolContext, ToolError, ToolSpec};
use crate::{Agent, BoxFuture, StateId};

/// An async function. `A` is the type of its arguments.
pub(super) struct Function<A, F> {
    run: F,
    /// The schema comes from `A`. Then serde decides what fits, after the values are converted. Else the schema of the program counts.
    is_typed: bool,
    arguments: PhantomData<fn(A)>,
}

impl<A, F, B> Function<A, F>
where
    A: DeserializeOwned,
    F: Fn(A, ToolContext) -> B,
{
    pub(super) const fn new(run: F, is_typed: bool) -> Self {
        Self {
            run,
            is_typed,
            arguments: PhantomData,
        }
    }

    fn start(&self, arguments: JsonMap, context: ToolContext) -> Result<B, ArgumentError> {
        let arguments = serde_json::from_value(Value::Object(arguments))
            .map_err(|error| ArgumentError::from(&error))?;
        Ok((self.run)(arguments, context))
    }
}

impl<A, F, B> ToolBody for Function<A, F>
where
    A: DeserializeOwned,
    F: Fn(A, ToolContext) -> B + Send + Sync,
    B: Future<Output: IntoToolOutput> + Send + 'static,
{
    fn check(&self, spec: &ToolSpec, arguments: JsonMap) -> Result<JsonMap, ArgumentError> {
        let mut value = Value::Object(if self.is_typed {
            arguments
        } else {
            spec.check(arguments)?
        });
        let converter = Converter {
            root: &spec.parameters,
            reads_text: self.is_typed,
        };
        if self.is_typed {
            converter.convert(&mut value);
        }
        // The value is only for this question. `call` reads the arguments again, after the limits.
        let mut result = A::deserialize(&value).map(drop);
        if result.is_err() && !self.is_typed {
            // The check looks at the top only. serde also refuses `3.0` for a whole number inside of an object or a list.
            converter.convert(&mut value);
            result = A::deserialize(&value).map(drop);
        }
        let Err(error) = result else {
            // A schema that the program wrote is checked as in Python, without its limits.
            let limit = self.is_typed.then(|| &*spec.parameters);
            if let Some((path, rule)) = limit.and_then(|schema| find_broken_limit(&value, schema)) {
                let detail = format!("Invalid arguments for '{}': {path} {rule}", spec.name);
                return Err(ArgumentError::new(path, rule, detail));
            }
            return Ok(match value {
                Value::Object(arguments) => arguments,
                _ => JsonMap::new(),
            });
        };
        let mut problem = ArgumentError::from(&error);
        problem.detail = format!("Invalid arguments for '{}': {error}", spec.name);
        if let Some((path, rule)) = find_problem(&value, &spec.parameters) {
            problem.path = path;
            problem.rule = rule;
        }
        Err(problem)
    }

    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        let call = self.start(arguments, context);
        Box::pin(async move { call?.await.into_tool_output() })
    }

    fn call_raw(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Value, ToolError>> {
        let call = self.start(arguments, context);
        Box::pin(async move { call?.await.into_value() })
    }
}

/// Turns the plain result of a tool into something else.
pub(super) struct Parsed<P> {
    pub(super) body: Arc<dyn ToolBody>,
    pub(super) parse: P,
}

impl<P, O> ToolBody for Parsed<P>
where
    P: Fn(Value) -> O + Send + Sync,
    O: IntoToolOutput,
{
    fn check(&self, spec: &ToolSpec, arguments: JsonMap) -> Result<JsonMap, ArgumentError> {
        self.body.check(spec, arguments)
    }

    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        let call = self.body.call_raw(arguments, context);
        Box::pin(async move { (self.parse)(call.await?).into_parsed_output() })
    }

    fn call_raw(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Value, ToolError>> {
        self.body.call_raw(arguments, context)
    }

    fn agent(&self) -> Option<&Arc<dyn Agent>> {
        self.body.agent()
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.body.state_ids()
    }
}

/// Makes an async function of one that blocks its thread.
pub(super) fn on_own_thread<A, F, O>(
    run: F,
) -> impl Fn(A, ToolContext) -> BoxFuture<'static, Result<O, ToolError>> + Send + Sync + 'static
where
    A: Send + 'static,
    F: Fn(A) -> O + Send + Sync + 'static,
    O: Send + 'static,
{
    let run = Arc::new(run);
    move |arguments, _| {
        let run = Arc::clone(&run);
        Box::pin(async move {
            let work = tokio::task::spawn_blocking(move || run(arguments));
            work.await.map_err(ToolError::failed)
        })
    }
}

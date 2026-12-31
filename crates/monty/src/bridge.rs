//! Runs a program and answers its questions.

use std::collections::BTreeMap;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::ToolError;
use agent_framework_core::types::JsonMap;
use agent_framework_tools::sandbox::{HostCalls, HostFailure};
use futures_util::future::try_join_all;
use serde_json::Value;
use tokio::time::{Instant, timeout};

use super::{Answer, CallAnswer, MontyError, MontyRuntime, Program, Step};

/// `asyncio.gather` works without an import.
const PRELUDE: &str = "import asyncio\n\n";
/// The function for a tool whose name is no name in Python.
const CALL_TOOL: &str = "call_tool";
/// The interpreter keeps its own limits. When it needs this much longer, it is broken, and it ends from here.
const GRACE: Duration = Duration::from_secs(10);

/// What a program gave.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Outcome {
    /// The value of the last line.
    pub value: Value,
    /// What it printed.
    pub printed: String,
    /// Whether the end of the printed text is missing.
    pub is_cut: bool,
}

impl Outcome {
    /// What a program gave.
    #[must_use]
    pub fn new(value: Value, printed: impl Into<String>, is_cut: bool) -> Self {
        Self {
            value,
            printed: printed.into(),
            is_cut,
        }
    }
}

/// Runs a program to its end. A drop of this future ends the program and its calls of tools.
///
/// # Errors
///
/// The inner error is the one of the code. The outer one comes from a tool that wants to stop the whole run.
pub async fn run(
    runtime: &dyn MontyRuntime,
    mut program: Program,
    calls: &HostCalls,
) -> Result<Result<Outcome, MontyError>, ToolError> {
    program.code.insert_str(0, PRELUDE);
    let output = program.output.clone();
    let has_mounts = !program.mounts.is_empty();
    let mut clock = Clock::new(program.limits.whole_time());
    let (mut session, mut step) = match clock.watch(runtime.start(program)).await {
        Ok(started) => started,
        Err(error) => return Ok(Err(error)),
    };
    let mut waiting = BTreeMap::new();
    loop {
        let answer = match step {
            Step::Done(value) => {
                let (printed, is_cut) = output.read();
                return Ok(Ok(Outcome {
                    value,
                    printed,
                    is_cut,
                }));
            }
            Step::Call {
                id,
                name,
                args,
                kwargs,
            } => match plan(&name, args, kwargs, calls) {
                Ok(call) => {
                    waiting.insert(id, call);
                    Answer::Later
                }
                Err(failure) => Answer::Raise(failure),
            },
            Step::System { .. } if has_mounts => Answer::FromMounts,
            Step::System { .. } => {
                let text = "OS and filesystem calls are not available.";
                Answer::Raise(HostFailure::new("PermissionError", text))
            }
            Step::Name(name) => {
                let text = format!("Name lookup not supported: '{name}'");
                return Ok(Err(MontyError::Unsupported(text)));
            }
            Step::Wait(ids) => match results(ids, &mut waiting, calls).await? {
                Ok(results) => Answer::Results(results),
                Err(error) => return Ok(Err(error)),
            },
        };
        step = match clock.watch(session.resume(answer)).await {
            Ok(step) => step,
            Err(error) => return Ok(Err(error)),
        };
    }
}

/// A call of a tool that did not start yet.
type Planned = (String, JsonMap);

/// Finds the tool of a call. These errors are about the code only, so the code always sees them.
fn plan(
    name: &str,
    args: Vec<Value>,
    kwargs: JsonMap,
    calls: &HostCalls,
) -> Result<Planned, HostFailure> {
    if calls.find(name).is_some() {
        if args.is_empty() {
            return Ok((name.to_owned(), kwargs));
        }
        let text =
            format!("{name} accepts keyword arguments only. Use keyword arguments for parameters.");
        return Err(HostFailure::new("TypeError", text));
    }
    if name != CALL_TOOL {
        let text = format!("Function '{name}' is not available.");
        return Err(HostFailure::new("NameError", text));
    }
    let wrong = |text: &str| Err(HostFailure::new("ValueError", text));
    let mut args = args.into_iter();
    let Some(tool) = args.next() else {
        return wrong("call_tool requires a tool name as the first argument.");
    };
    let tool = match tool {
        Value::String(tool) if !tool.is_empty() => tool,
        _ => return wrong("Tool name must be a non-empty string."),
    };
    if args.next().is_some() {
        return wrong(
            "call_tool accepts only the tool name as a positional argument. Use keyword arguments for parameters.",
        );
    }
    if calls.find(&tool).is_none() {
        return Err(calls.unknown(&tool));
    }
    Ok((tool, kwargs))
}

/// Runs all these calls at the same time.
async fn results(
    ids: Vec<u32>,
    waiting: &mut BTreeMap<u32, Planned>,
    calls: &HostCalls,
) -> Result<Result<Vec<(u32, CallAnswer)>, MontyError>, ToolError> {
    let mut planned = Vec::new();
    for id in ids {
        let Some(call) = waiting.remove(&id) else {
            let text = format!("Unknown future call ID: {id}");
            return Ok(Err(MontyError::Runtime(text)));
        };
        planned.push((id, call));
    }
    let running = planned.into_iter().map(|(id, (name, kwargs))| async move {
        let answer = calls.call(&name, kwargs).await?;
        Ok((id, answer))
    });
    try_join_all(running).await.map(Ok)
}

/// Counts the time that the interpreter needs. The time of the tools is not in it.
struct Clock {
    limit: Option<Duration>,
    used: Duration,
}

impl Clock {
    fn new(limit: Option<Duration>) -> Self {
        Self {
            limit,
            used: Duration::ZERO,
        }
    }

    async fn watch<T>(
        &mut self,
        step: BoxFuture<'_, Result<T, MontyError>>,
    ) -> Result<T, MontyError> {
        let Some(limit) = self.limit else {
            return step.await;
        };
        let start = Instant::now();
        let left = limit.saturating_add(GRACE).saturating_sub(self.used);
        let result = timeout(left, step).await;
        self.used += start.elapsed();
        result.unwrap_or(Err(MontyError::Timeout(limit)))
    }
}

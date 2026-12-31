//! The scripted tools of a scenario, and the record of what they did.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::types::{JsonMap, ToolOutput};
use agent_framework_core::{Tool, ToolContext, ToolError};
use agent_framework_engine::enqueue_messages;
use serde_json::{Value, json};
use tokio::sync::Notify;
use versus::ToolResult;

use crate::Failure;
use crate::input::contents;

/// What the tools did in each turn, and how often each one ran in the whole scenario.
///
/// The log is the world outside of the agent, so a restart does not reset it.
#[derive(Clone, Default)]
pub(crate) struct ToolLog(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    turns: Vec<Vec<Call>>,
    started: BTreeMap<String, usize>,
    /// The tools that wait now. Only tools with a delay are in this list.
    waiting: Vec<String>,
    /// The caller leaves when the tool with this name starts.
    leaves: Option<(String, Arc<Notify>)>,
}

struct Call {
    tool: String,
    arguments: JsonMap,
    while_waiting: Vec<String>,
    outcome: &'static str,
}

impl Call {
    fn to_json(&self) -> Value {
        let mut json =
            json!({"tool": self.tool, "arguments": self.arguments, "outcome": self.outcome});
        if !self.while_waiting.is_empty()
            && let Some(json) = json.as_object_mut()
        {
            let names = self.while_waiting.clone();
            json.insert("while_waiting".to_owned(), names.into());
        }
        json
    }
}

impl ToolLog {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts the list of a turn. The answer tells when the tool `leave_at` starts.
    pub(crate) fn begin_turn(&self, leave_at: Option<&str>) -> Arc<Notify> {
        let leaves = Arc::new(Notify::new());
        let mut state = self.lock();
        state.turns.push(Vec::new());
        state.leaves = leave_at.map(|name| (name.to_owned(), Arc::clone(&leaves)));
        leaves
    }

    /// The calls of each turn, as they are now. A tool that goes on after its turn is still there.
    pub(crate) fn turns(&self) -> Vec<Vec<Value>> {
        let state = self.lock();
        let turns = state.turns.iter();
        turns
            .map(|calls| calls.iter().map(Call::to_json).collect())
            .collect()
    }

    /// Writes the start of a call down, and says how often the tool ran before.
    fn start(&self, tool: &str, arguments: JsonMap) -> (Started, usize) {
        let mut state = self.lock();
        let before = state.started.entry(tool.to_owned()).or_default();
        let count = *before;
        *before += 1;
        let call = Call {
            tool: tool.to_owned(),
            arguments,
            while_waiting: state.waiting.clone(),
            outcome: "running",
        };
        let turn = state.turns.len().saturating_sub(1);
        let calls = state.turns.last_mut();
        let place = calls.map_or(0, |calls| {
            calls.push(call);
            calls.len() - 1
        });
        if let Some((name, leaves)) = &state.leaves
            && name == tool
        {
            leaves.notify_one();
        }
        let started = Started {
            log: self.clone(),
            place: (turn, place),
            waits_as: None,
            outcome: None,
        };
        (started, count)
    }
}

/// A call that runs. When it is dropped without an outcome, the framework cancelled it.
struct Started {
    log: ToolLog,
    place: (usize, usize),
    waits_as: Option<String>,
    outcome: Option<&'static str>,
}

impl Started {
    async fn wait(&mut self, tool: &str, delay_ms: u64) {
        if delay_ms == 0 {
            return;
        }
        self.log.lock().waiting.push(tool.to_owned());
        self.waits_as = Some(tool.to_owned());
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        self.stop_waiting();
    }

    fn stop_waiting(&mut self) {
        let Some(name) = self.waits_as.take() else {
            return;
        };
        let waiting = &mut self.log.lock().waiting;
        if let Some(place) = waiting.iter().position(|known| *known == name) {
            waiting.remove(place);
        }
    }

    fn end(mut self, outcome: &'static str) {
        self.outcome = Some(outcome);
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        self.stop_waiting();
        let (turn, place) = self.place;
        let mut state = self.log.lock();
        let call = state
            .turns
            .get_mut(turn)
            .and_then(|calls| calls.get_mut(place));
        if let Some(call) = call {
            call.outcome = self.outcome.unwrap_or("cancelled");
        }
    }
}

/// Makes a tool that follows the script.
pub(crate) fn build(spec: &versus::Tool, log: &ToolLog) -> Result<Tool, Failure> {
    let schema = match &spec.parameters {
        Some(schema) => Value::Object(schema.clone()),
        None => json!({"type": "object", "properties": {}}),
    };
    let tool = if spec.host_answers {
        Tool::declaration(&spec.name, &spec.description, schema)
    } else {
        let script = Arc::new(Script::of(spec, log)?);
        let run = move |arguments: JsonMap, context: ToolContext| {
            let script = Arc::clone(&script);
            async move { script.run(arguments, &context).await }
        };
        Tool::with_schema(&spec.name, &spec.description, schema, run)
    };
    let limit = |limit: Option<u64>| -> Result<Option<u32>, Failure> {
        let limit = limit.map(u32::try_from).transpose();
        let limit = limit.map_err(|error| error.to_string())?;
        Ok(limit.and_then(NonZeroU32::new).map(NonZeroU32::get))
    };
    let (calls, failures) = (
        limit(spec.max_invocations)?,
        limit(spec.max_invocation_exceptions)?,
    );
    let needs_approval = match spec.approval.as_deref() {
        Some("always_require") => true,
        None | Some("never_require") => false,
        Some(other) => return Err(format!("no approval mode: {other}")),
    };
    Ok(tool.change(|facts| {
        facts.needs_approval = needs_approval;
        facts.max_calls = calls;
        facts.max_failures = failures;
    }))
}

/// What one tool does.
struct Script {
    name: String,
    results: Vec<ToolResult>,
    log: ToolLog,
}

impl Script {
    fn of(spec: &versus::Tool, log: &ToolLog) -> Result<Self, Failure> {
        let mut results = spec.results.clone();
        if results.is_empty() {
            results.extend(spec.result.clone());
        }
        if results.is_empty() {
            return Err(format!("the tool {} has no result", spec.name));
        }
        Ok(Self {
            name: spec.name.clone(),
            results,
            log: log.clone(),
        })
    }

    async fn run(
        &self,
        arguments: JsonMap,
        context: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        let (mut started, count) = self.log.start(&self.name, arguments);
        let result = self.results.get(count).or(self.results.last());
        let result = result.ok_or_else(|| ToolError::message("the script is empty"))?;
        started.wait(&self.name, result.delay_ms).await;
        if let (Some(text), Some(session)) = (&result.steer, &context.session) {
            enqueue_messages(session, text.as_str())?;
        }
        if let Some(error) = &result.error {
            started.end("failed");
            return Err(ToolError::message(error));
        }
        started.end("returned");
        match &result.contents {
            Some(list) => {
                let list = contents(Value::Array(list.clone())).map_err(ToolError::message)?;
                Ok(list.into())
            }
            None => Ok(result.value.clone().unwrap_or_default().into()),
        }
    }
}

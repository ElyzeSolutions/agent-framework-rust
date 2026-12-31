//! Asks the gates about the new calls of the model, before anybody else hears of them.

use std::panic::{AssertUnwindSafe, catch_unwind};

use agent_framework_core::types::Content;
use agent_framework_core::{GateAnswer, ToolCall};

use super::classify::find;
use super::one_call::prepare;
use super::{Answered, result};
use crate::contents::name_of;
use crate::run::Run;

/// The model reads it when a gate broke. Without its answer, nobody knows whether the call is allowed.
const BROKEN: &str = "Error: The check of this call failed. The tool did not run.";

/// The answers of the gates, for each call. `None`: the call goes its normal way. No gate sees a call with an unknown name.
pub(super) fn ask(calls: &[Content], run: &Run) -> Vec<Option<Answered>> {
    if run.setup.gates.is_empty() {
        return calls.iter().map(|_| None).collect();
    }
    let tools = run.tools.snapshot();
    let host_tools = &run.setup.config.host_tools;
    let context = run.tool_context();
    let ask = |call: &Content| {
        let name = name_of(call);
        let tool = find(name, &tools).or_else(|| find(name, host_tools))?;
        let prepared = prepare(&context, call, tool, false);
        let (content, is_refused) = match first_answer(run, &prepared.call) {
            GateAnswer::Pass => return None,
            GateAnswer::Answer(contents) => (result::of(call, contents), false),
            GateAnswer::Refuse(text) => (result::text(call, text), true),
            // A new kind of answer that this loop does not know must not let the call pass.
            _ => (result::text(call, BROKEN), true),
        };
        Some(Answered {
            call: call.clone(),
            result: content,
            is_refused,
        })
    };
    calls.iter().map(ask).collect()
}

/// The first answer that does not let the call pass.
fn first_answer(run: &Run, call: &ToolCall) -> GateAnswer {
    let answers = run.setup.gates.iter().map(|gate| {
        let answer = catch_unwind(AssertUnwindSafe(|| gate.check(call)));
        answer.unwrap_or_else(|_| {
            tracing::error!("A gate of tool calls panicked. The call is refused.");
            GateAnswer::Refuse(BROKEN.to_owned())
        })
    });
    let mut answers = answers.filter(|answer| *answer != GateAnswer::Pass);
    answers.next().unwrap_or(GateAnswer::Pass)
}

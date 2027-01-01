//! Asks the gates about the calls of the model, before anybody else hears of them.

use std::panic::{AssertUnwindSafe, catch_unwind};

use agent_framework_core::types::Content;
use agent_framework_core::{GateAnswer, Tool, ToolCall, ToolGate};

use super::classify::{approval_request, find, is_for_host, with_forced};
use super::one_call::prepare;
use super::{Answered, Step, result};
use crate::contents::{name_of, unreadable};
use crate::run::Run;

/// The model reads it when a gate broke. Without its answer, nobody knows whether the call is allowed.
const BROKEN: &str = "Error: The check of this call failed. The tool did not run.";

/// When the gates look at a call.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// The model made the call now.
    New,
    /// The call waited. Only a call for the caller has this look: around each other one is middleware.
    Released,
}

/// What a gate wants for a call that it does not let pass.
pub(super) enum Gated {
    Answered(Box<Answered>),
    /// The request to a person.
    Ask(Box<Content>),
}

impl From<Gated> for Step {
    fn from(gated: Gated) -> Self {
        match gated {
            Gated::Answered(answered) => Self::Answered(answered),
            Gated::Ask(request) => Self::Show(*request),
        }
    }
}

/// The answers of the gates, for each call. `None`: the call goes its normal way. No gate sees a call with an unknown name. A call that the
/// model client could not read has its error as the answer.
pub(super) fn ask(calls: &[Content], run: &Run, look: Look) -> Vec<Option<Gated>> {
    calls
        .iter()
        .map(|call| one(call, run, look, None))
        .collect()
}

/// The second look at a call for the caller. `approval` is the request that a person answered with yes.
pub(crate) fn ask_released(call: &Content, run: &Run, approval: Option<String>) -> Option<Step> {
    one(call, run, Look::Released, approval).map(Step::from)
}

fn one(call: &Content, run: &Run, look: Look, approval: Option<String>) -> Option<Gated> {
    if let Some(problem) = unreadable(call) {
        // No tool, no gate and no person may use its arguments.
        let result = result::unreadable(call, problem, &run.setup.config);
        return Some(answered(call, result, true, false));
    }
    let gates = &run.setup.gates;
    if gates.is_empty() {
        return None;
    }
    let name = name_of(call);
    let tool = find(name, &run.tools.snapshot());
    let host_tool = find(name, &run.setup.config.host_tools);
    let is_for_host = is_for_host(tool.as_ref(), host_tool.as_ref());
    if look == Look::Released && !is_for_host {
        return None;
    }
    let prepared = prepare(&run.tool_context(), call, tool.or(host_tool)?, approval).call;
    let prepared = if is_for_host {
        prepared.for_host()
    } else {
        prepared
    };
    let answer = catch_unwind(AssertUnwindSafe(|| first_answer(gates, &prepared, look)));
    let answer = answer.unwrap_or_else(|_| {
        tracing::error!("A gate of tool calls panicked. The call is refused.");
        GateAnswer::Refuse(BROKEN.to_owned())
    });
    let answered = |result, is_refused, ends| answered(call, result, is_refused, ends);
    Some(match answer {
        GateAnswer::Pass => return None,
        GateAnswer::Answer(contents) => answered(result::of(call, contents), false, false),
        GateAnswer::End(contents) => answered(result::of(call, contents), true, true),
        GateAnswer::Refuse(text) => answered(result::text(call, text), true, false),
        GateAnswer::Ask(question) => match request(call, prepared.tool(), &question) {
            Some(request) => Gated::Ask(Box::new(request)),
            None => answered(result::text(call, BROKEN), true, false),
        },
        // A new kind of answer that this loop does not know must not let the call pass.
        _ => answered(result::text(call, BROKEN), true, false),
    })
}

fn answered(call: &Content, result: Content, is_refused: bool, ends: bool) -> Gated {
    Gated::Answered(Box::new(Answered {
        call: call.clone(),
        result,
        is_refused,
        ends,
    }))
}

/// The first answer that does not let the call pass. The other gates see what it gives the model.
fn first_answer(gates: &[std::sync::Arc<dyn ToolGate>], call: &ToolCall, look: Look) -> GateAnswer {
    let answers = gates.iter().map(|gate| match look {
        Look::New => gate.check(call),
        Look::Released => gate.check_released(call),
    });
    let mut answers = answers.enumerate();
    let Some((place, mut answer)) = answers.find(|(_, answer)| *answer != GateAnswer::Pass) else {
        return GateAnswer::Pass;
    };
    if let GateAnswer::Answer(contents) | GateAnswer::End(contents) = &mut answer {
        let others = gates
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != place);
        for (_, gate) in others {
            gate.see_answer(call, contents);
        }
    }
    answer
}

/// The question of a gate about exactly this call. `None`: it is no question.
fn request(call: &Content, tool: &Tool, question: &Content) -> Option<Content> {
    let id = &question.as_approval_request()?.id;
    let mut request = approval_request(call.clone(), None);
    if !id.is_empty()
        && let Some(request) = request.as_approval_request_mut()
    {
        request.id.clone_from(id);
    }
    request
        .additional_properties
        .extend(question.additional_properties.clone());
    // They come last: a gate cannot hide that the program sets an argument.
    Some(with_forced(request, tool))
}

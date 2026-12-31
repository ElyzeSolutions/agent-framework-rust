//! Decides what happens with each call of an answer. It looks at the complete batch before one call runs.

use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use agent_framework_core::{Tool, ToolRunner};

use super::gates::{self, Gated, Look};
use super::{Executable, Step};
use crate::approvals::{CallRef, Held};
use crate::contents::name_of;
use crate::run::Run;

/// Who must act on a call.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// A person must approve it first.
    Person,
    /// The caller runs it.
    Host,
    /// This loop runs it.
    Loop,
    /// No tool has the name.
    Nobody,
    /// A gate answered it already. Nobody waits for it.
    Gate,
}

/// The calls of one answer, with what happens to each.
#[derive(Default)]
pub(crate) struct Sorted {
    pub(crate) steps: Vec<Step>,
    /// The calls that wait in the session.
    pub(crate) held: Held,
}

/// Sorts the calls of one answer that waited.
///
/// With a session that holds approvals, a call that could run waits beside a call that must wait. Then all results come in the
/// order of the model, and the caller sees no request for it. Without such a session nobody could release it later: it needs an
/// approval of its own, or it runs now beside a call of the host. A tool that is [immediate](Tool::immediate) never waits for the host.
///
/// # Errors
///
/// A call has an unknown name, and the settings say that this stops the run. It wins over all pauses.
pub(crate) fn classify(calls: Vec<Content>, run: &Run) -> Result<Sorted> {
    let answers = gates::ask(&calls, run, Look::Released);
    sort(calls, answers, run)
}

/// The same for the calls of a new answer of the model. The gates look at them first.
///
/// # Errors
///
/// See [`classify`].
pub(crate) fn classify_new(calls: Vec<Content>, run: &Run) -> Result<Sorted> {
    let answers = gates::ask(&calls, run, Look::New);
    sort(calls, answers, run)
}

fn sort(calls: Vec<Content>, answers: Vec<Option<Gated>>, run: &Run) -> Result<Sorted> {
    let tools = run.tools.snapshot();
    let config = &run.setup.config;
    let owners: Vec<Owner> = calls
        .iter()
        .zip(&answers)
        .map(|(call, answer)| match answer {
            Some(Gated::Answered(_)) => Owner::Gate,
            Some(Gated::Ask(_)) => Owner::Person,
            None => owner(call, &tools, &config.host_tools),
        })
        .collect();
    if config.stops_on_unknown_tool
        && let Some((call, _)) = calls
            .iter()
            .zip(&owners)
            .find(|(_, owner)| **owner == Owner::Nobody)
    {
        let text = super::result::not_found(name_of(call));
        return Err(Error::new(ErrorKind::Tool, text));
    }
    let must_ask = owners.contains(&Owner::Person);
    let has_host = owners.contains(&Owner::Host);
    let can_wait = run.approval_session().is_some();
    let mut sorted = Sorted::default();
    if must_ask || has_host {
        // Also the answered calls: their results wait with the others at a service, and all of them keep the order of the model.
        sorted.held.order = calls.iter().map(CallRef::of).collect();
    }
    for ((call, owner), answer) in calls.into_iter().zip(owners).zip(answers) {
        if let Some(answer) = answer {
            sorted.steps.push(answer.into());
            continue;
        }
        let ask = |call| {
            let host_tool = || find(name_of(&call), &config.host_tools);
            let tool = find(name_of(&call), &tools).or_else(host_tool);
            approval_request(call, tool.as_ref())
        };
        sorted.steps.push(match owner {
            Owner::Host => Step::Show(pause(call)),
            Owner::Loop if must_ask && can_wait => {
                sorted.held.hidden.push(ask(call.clone()));
                Step::Wait(call)
            }
            Owner::Loop if has_host && can_wait && !must_ask && !is_immediate(&call, &tools) => {
                sorted.held.deferred.push(call.clone());
                Step::Wait(call)
            }
            _ if must_ask => Step::Show(ask(call)),
            Owner::Nobody if has_host => Step::Show(pause(call)),
            _ => Step::Run(Executable {
                tool: find(name_of(&call), &tools),
                call,
                approval: None,
            }),
        });
    }
    Ok(sorted)
}

/// True when the caller runs the calls of this tool.
pub(super) fn is_for_host(tool: Option<&Tool>, host_tool: Option<&Tool>) -> bool {
    host_tool.is_some() || tool.is_some_and(|tool| matches!(tool.runner(), ToolRunner::Host))
}

fn owner(call: &Content, tools: &[Tool], host_tools: &[Tool]) -> Owner {
    let name = name_of(call);
    let (tool, host_tool) = (find(name, tools), find(name, host_tools));
    let needs_approval =
        |tool: &Option<Tool>| tool.as_ref().is_some_and(|tool| tool.spec().needs_approval);
    if needs_approval(&tool) || needs_approval(&host_tool) {
        return Owner::Person;
    }
    if is_for_host(tool.as_ref(), host_tool.as_ref()) {
        return Owner::Host;
    }
    if tool.is_some() {
        Owner::Loop
    } else {
        Owner::Nobody
    }
}

fn is_immediate(call: &Content, tools: &[Tool]) -> bool {
    find(name_of(call), tools).is_some_and(|tool| tool.spec().is_immediate)
}

/// The tool with a name. A tool of the service has no name of its own.
pub(crate) fn find(name: &str, tools: &[Tool]) -> Option<Tool> {
    let mut tools = tools.iter();
    let tool = tools.find(|tool| !name.is_empty() && tool.name() == name);
    tool.cloned()
}

/// The call as a request to the caller.
pub(crate) fn pause(mut call: Content) -> Content {
    call.user_input_request = true;
    if let Some(call) = call.as_function_call_mut() {
        let call_id = &call.call_id;
        call.id.get_or_insert_with(|| call_id.clone());
    }
    call
}

/// The question to a person whether a call may run. It has the id of the call, and the names of the arguments that the tool does not take
/// from the model.
pub(crate) fn approval_request(call: Content, tool: Option<&Tool>) -> Content {
    let body = call.as_function_call();
    let id = body.map(|body| body.id.clone().unwrap_or_else(|| body.call_id.clone()));
    let request = Content::approval_request(id.unwrap_or_default(), call);
    match tool {
        Some(tool) => with_forced(request, tool),
        None => request,
    }
}

/// The request with the names of the arguments that the program sets.
pub(crate) fn with_forced(request: Content, tool: &Tool) -> Content {
    request.with_forced_arguments(tool.spec().forced_arguments.iter().map(String::as_str))
}

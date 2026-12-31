//! Decides what happens with each call of an answer. It looks at the complete batch before one call runs.

use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use agent_framework_core::{Tool, ToolRunner};

use super::{Executable, Step};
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
}

/// Sorts the calls of one answer.
///
/// # Errors
///
/// A call has an unknown name, and the settings say that this stops the run. It wins over all pauses.
pub(crate) fn classify(calls: Vec<Content>, run: &Run) -> Result<Vec<Step>> {
    let tools = run.tools.snapshot();
    let config = &run.setup.config;
    let owners: Vec<Owner> = calls
        .iter()
        .map(|call| owner(call, &tools, &config.host_tools))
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
    let mut steps = Vec::with_capacity(calls.len());
    // The approvals part changes this: with a session that holds approvals, the calls that could run wait with the others.
    for (call, owner) in calls.into_iter().zip(owners) {
        steps.push(match owner {
            Owner::Host => Step::Show(pause(call)),
            _ if must_ask => Step::Show(approval_request(call)),
            Owner::Nobody if has_host => Step::Show(pause(call)),
            _ => Step::Run(Executable {
                tool: find(name_of(&call), &tools),
                call,
                is_approved: false,
            }),
        });
    }
    Ok(steps)
}

fn owner(call: &Content, tools: &[Tool], host_tools: &[Tool]) -> Owner {
    let name = name_of(call);
    let (tool, host_tool) = (find(name, tools), find(name, host_tools));
    let needs_approval =
        |tool: &Option<Tool>| tool.as_ref().is_some_and(|tool| tool.spec().needs_approval);
    if needs_approval(&tool) || needs_approval(&host_tool) {
        return Owner::Person;
    }
    if host_tool.is_some() {
        return Owner::Host;
    }
    match tool.as_ref().map(Tool::runner) {
        Some(ToolRunner::Host) => Owner::Host,
        Some(_) => Owner::Loop,
        None => Owner::Nobody,
    }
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

/// The question to a person whether a call may run. It has the id of the call.
pub(crate) fn approval_request(call: Content) -> Content {
    let body = call.as_function_call();
    let id = body.map(|body| body.id.clone().unwrap_or_else(|| body.call_id.clone()));
    Content::approval_request(id.unwrap_or_default(), call)
}

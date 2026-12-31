//! Names of workflows and of their executors.

use agent_framework_core::types::Result;

use super::child::REQUEST_SEPARATOR;
use super::{AddressVersion, PREFIX};
use crate::invalid;

/// The most characters of an executor id.
pub const MAX_EXECUTOR_ID: usize = 128;

/// Stands for the input of the workflow where a message needs the id of an executor.
pub const WORKFLOW_INPUT: &str = "input";

const GENERATED: &str = "WorkflowBuilder-";

/// The name of the orchestration of a workflow.
///
/// # Errors
///
/// The name is not allowed, see [`check_workflow_name`].
pub fn orchestration_name(workflow: &str, version: AddressVersion) -> Result<String> {
    check_workflow_name(workflow)?;
    version.name(workflow)
}

/// The workflow of an orchestration, or `None` when the orchestration is not one of a workflow in this generation.
#[must_use]
pub fn workflow_name(orchestration: &str, version: AddressVersion) -> Option<&str> {
    let name = orchestration.strip_prefix(version.prefix())?;
    (!name.is_empty()).then_some(name)
}

/// An executor together with its workflow. So two workflows can have executors with the same id.
#[must_use]
pub fn scoped_executor_id(workflow: &str, executor: &str) -> String {
    format!("{workflow}-{executor}")
}

/// The name of the activity that runs an executor.
#[must_use]
pub fn activity_name(workflow: &str, executor: &str) -> String {
    format!("{PREFIX}{workflow}-{executor}")
}

/// Checks that a workflow can have this name in the scheduler and in an address of the web.
///
/// A wrong name is refused and never changed: another name would leave running workflows without their code.
///
/// # Errors
///
/// The name is empty, was made by the builder, or has other characters than `[A-Za-z][A-Za-z0-9_-]{0,62}`.
pub fn check_workflow_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(invalid("Workflow name must be a non-empty string."));
    }
    if is_generated_name(name) {
        return Err(invalid(format!(
            "Workflow name '{name}' is an auto-generated WorkflowBuilder name, which is not stable across restarts. Give the \
             workflow an explicit name before hosting it durably."
        )));
    }
    let is_valid = name.len() <= 63
        && name.starts_with(|first: char| first.is_ascii_alphabetic())
        && (name.bytes()).all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));
    if !is_valid {
        return Err(invalid(format!(
            "Workflow name '{name}' is invalid. Use 1-63 characters consisting of ASCII letters, digits, '_' or '-', and starting \
             with a letter."
        )));
    }
    Ok(())
}

/// True for the name that a workflow builder makes when the program gives none. It changes with each start.
#[must_use]
pub fn is_generated_name(name: &str) -> bool {
    let Some(id) = name.strip_prefix(GENERATED) else {
        return false;
    };
    let groups: Vec<_> = id.split('-').collect();
    groups.iter().map(|group| group.len()).eq([8, 4, 4, 4, 12])
        && (id.bytes()).all(|byte| byte == b'-' || byte.is_ascii_hexdigit())
}

/// Checks that an executor can have this id in a durable workflow.
///
/// # Errors
///
/// The id is empty, has more than [`MAX_EXECUTOR_ID`] characters, or has the [`REQUEST_SEPARATOR`].
pub fn check_executor_id(id: &str) -> Result<()> {
    if id.is_empty() {
        return Err(invalid("Executor id must be a non-empty string."));
    }
    if id.contains(REQUEST_SEPARATOR) {
        return Err(invalid(format!(
            "Executor id '{id}' contains the reserved sub-workflow request separator '{REQUEST_SEPARATOR}', which is used to \
             address nested human-in-the-loop requests. Rename the executor so its id does not contain that sequence."
        )));
    }
    let length = id.chars().count();
    if length > MAX_EXECUTOR_ID {
        let start: String = id.chars().take(32).collect();
        return Err(invalid(format!(
            "Executor id '{start}...' is too long ({length} > {MAX_EXECUTOR_ID}). Durable registered names and logical request \
             paths are derived from it; use a shorter id."
        )));
    }
    Ok(())
}

/// Checks an instance id that a program gives to the scheduler. It is used exactly as it is.
///
/// # Errors
///
/// The id is blank, has more than 100 characters or others than printable ASCII, or starts with `@`.
pub fn check_instance_id(id: &str) -> Result<()> {
    let is_valid = (1..=100).contains(&id.len())
        && !id.trim().is_empty()
        && !id.starts_with('@')
        && id.bytes().all(|byte| (0x20..=0x7e).contains(&byte));
    if is_valid {
        return Ok(());
    }
    Err(invalid(
        "DTS instance ID must be nonblank, 1-100 printable ASCII characters and not start with '@'.",
    ))
}

/// The id of a message that a workflow puts into the conversation of its agents.
///
/// `position` is the place in this conversation, so a replay gives the same id. An agent can see which messages it already knows.
#[must_use]
pub fn message_id(executor: &str, position: usize) -> String {
    format!("wf_{executor}_{position}")
}

/// The executor and the position in an id of [`message_id`].
#[must_use]
pub fn parse_message_id(id: &str) -> Option<(&str, usize)> {
    let (executor, position) = id.strip_prefix("wf_")?.rsplit_once('_')?;
    let is_number = !position.is_empty() && position.bytes().all(|byte| byte.is_ascii_digit());
    (!executor.is_empty() && is_number).then_some((executor, position.parse().ok()?))
}

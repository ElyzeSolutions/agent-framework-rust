//! Texts for the model. They are the ones of the Python version.

/// `{background_agents}` becomes the list of the agents.
pub(super) const INSTRUCTIONS: &str = "\
## Background Agents

You have access to background agents that can perform work on your behalf.

- Use the `background_agents_*` tools to start tasks on background agents and check their results.
- Creating a background task does not block, and background tasks run concurrently.
- Important: Always wait for outstanding tasks to finish before you finish processing.
- Important: After retrieving results from a completed task, clear it with background_agents_clear_completed_task to free memory, \
unless you plan to continue it with background_agents_continue_task.

{background_agents}";

pub(super) const START: &str =
    "Start a background task on a named agent. Returns a confirmation with the task ID.";

pub(super) const WAIT: &str = "\
Wait until the first of the specified tasks completes or the configured timeout expires.

Returns the completed task's ID. On timeout, the tasks remain running and this tool can be called again to continue waiting.";

pub(super) const RESULTS: &str = "Get the text output of a background task by its ID.";

pub(super) const ALL: &str =
    "List all background tasks with their IDs, statuses, agent names, and descriptions.";

pub(super) const CONTINUE: &str =
    "Send follow-up input to a completed or failed task to resume its work.";

pub(super) const CLEAR: &str =
    "Remove a completed or failed task and release its session to free memory.";

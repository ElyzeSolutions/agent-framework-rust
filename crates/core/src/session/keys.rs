//! Names of the values that the framework keeps in the state of a session. The names are the ones of the Python version.

/// Requests for an approval, the groups of a pause, and standing rules.
pub const APPROVALS: &str = "tool_approval";
/// Results of tools that no accepted request and no history has yet.
pub const SETTLEMENT: &str = "_pending_function_settlement";
/// Counters and used time of a run that waits for a person.
pub const BUDGET: &str = "_function_invocation_budget_state";
/// Messages that wait for the next model call.
pub const LATE_MESSAGES: &str = "message_injection.pending_messages";
/// The history in memory.
pub const HISTORY: &str = "in_memory";
/// The calls that run now. The Python version does not know it and keeps it.
pub const OPEN_BATCH: &str = "_open_function_batch";
/// True while a workflow runs the agent. Then a history does not save the results of tools that wait next to a call for a computer:
/// the workflow gives them back together with the answer of the computer.
pub const DEFERRED_RESULTS: &str = "workflow.defer_computer_function_results";
/// Late messages that a run took and that no answer has carried. The Python version does not know it and keeps it.
pub const TAKEN_MESSAGES: &str = "_taken_late_messages";

/// The user for whom a hosted agent of a Foundry project works. The service trusts it, so only a program may set it, and never a request of
/// a user. An agent below another one that works with the same session gets it to read: it works for the same person.
pub const HOSTED_USER: &str = "foundry_hosted_agent_user_identity";
/// The handle of a hosted agent of a Foundry project: a machine of the service with files on it.
pub const HOSTED_SESSION: &str = "foundry_hosted_agent_session_id";

/// Names of the framework that do not start with `_`.
const WITHOUT_MARK: [&str; 6] = [
    APPROVALS,
    LATE_MESSAGES,
    HISTORY,
    DEFERRED_RESULTS,
    HOSTED_SESSION,
    HOSTED_USER,
];

/// True for a value of the program. Only such values go to an agent below another one that works with the same session, and back. And
/// only such values can come from a screen.
///
/// A name that starts with `_` belongs to the framework. So a new value of the framework, or of another version, stays with its agent
/// without any change here. An agent names more keys that belong to it, for example handles of a service, see
/// [`Agent::session_keys`](crate::Agent::session_keys).
#[must_use]
pub fn is_of_program(key: &str) -> bool {
    !key.starts_with('_') && !WITHOUT_MARK.contains(&key)
}
